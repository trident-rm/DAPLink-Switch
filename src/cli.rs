mod args;
mod settings;

#[cfg(target_os = "linux")]
use crate::linux::mount::{self, Request};
use crate::{
    engine::{Action, Demo, Device, Engine, Host, Outcome, State, REPLUG},
    profiles,
};
use anyhow::{ensure, Result};
pub use args::Cli;
use args::{Command, Options};
use clap::{
    builder::styling::{AnsiColor, Style},
    CommandFactory,
};
use std::path::PathBuf;

const ACCENT: Style = AnsiColor::Cyan.on_default();
const HEADING: Style = ACCENT.bold();
const SUCCESS: Style = AnsiColor::Green.on_default();
const WARNING: Style = AnsiColor::Yellow.on_default();
const ERROR: Style = AnsiColor::Red.on_default().bold();

pub fn print_error(message: &str) {
    anstream::eprintln!("{ERROR}DAPLink{ERROR:#} · {}", clean(message));
}

pub fn clean(s: &str) -> String {
    s.chars()
        .map(|x| {
            if x.is_control() || matches!(x,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                '�'
            } else {
                x
            }
        })
        .collect()
}

impl Cli {
    pub fn run(self) -> Result<u8> {
        let (opts, command) = self.resolve()?;
        if matches!(command, Command::Version) {
            print!("{}", Self::command().render_version());
            return Ok(0);
        }
        if opts.demo {
            let temp = tempfile::Builder::new().prefix("dap-demo-").tempdir()?;
            let demo = if opts.multi {
                Demo::multiple(temp.path())?
            } else {
                Demo::create(temp.path())?
            };
            opts.execute(command, temp.path().join("state"), &demo)
        } else {
            opts.execute(command, crate::data_dir()?, &crate::platform::System)
        }
    }
}

impl Options {
    fn report(&self, mut reply: Outcome, state: Option<&State>) -> Result<u8> {
        #[cfg(target_os = "linux")]
        let ok = !reply.unmount_failed;
        #[cfg(not(target_os = "linux"))]
        let ok = true;
        if self.json {
            if ok && reply.replug {
                reply.message.push_str(REPLUG);
            }
            println!(
                "{}",
                serde_json::json!({"Ok":ok,"Changed":reply.changed,
                "Message":reply.message,"RadioVerified":false,
                "ReplugRequired":reply.replug,"State":state})
            );
        } else if !ok {
            print_error(&reply.message);
        } else if !reply.message.is_empty() {
            let style = if reply.changed { SUCCESS } else { ACCENT };
            anstream::println!("{style}{}{style:#}", clean(&reply.message));
            if reply.replug {
                let emphasis = WARNING.bold();
                anstream::println!("{emphasis}【重要】{REPLUG}{emphasis:#}");
            }
        }
        Ok(if ok { 0 } else { 2 })
    }

    fn execute(&self, command: Command, home: PathBuf, host: &(dyn Host + Sync)) -> Result<u8> {
        let e = Engine { home, host };
        match command {
            Command::Version => {
                unreachable!("version is printed before opening the device backend")
            }
            Command::Config(_) => self.config(&e.home),
            Command::Sync(args) => self.sync(&e.home, args),
            Command::Tui(target) => crate::tui::run(
                e.home,
                host,
                &target.filter,
                !target.no_mouse,
                #[cfg(target_os = "linux")]
                !target.no_auto_mount,
            ),
            #[cfg(target_os = "linux")]
            Command::Mount {
                no_auto_unmount,
                args,
            } => self.report(
                mount::change(
                    &e.home,
                    &args.filter,
                    self.json,
                    Request::Mount { no_auto_unmount },
                )?,
                None,
            ),
            #[cfg(target_os = "linux")]
            Command::Unmount(args) => self.report(
                mount::change(&e.home, &args.filter, self.json, Request::Unmount)?,
                None,
            ),
            Command::Status(query) => {
                let state = e.query(&query.filter)?;
                if !self.json {
                    show(&e, &state);
                }
                self.report(Outcome::note(""), Some(&state))
            }
            Command::Set { id, args } => self.write(&e, args, Some(id)),
            Command::Undo(args) => self.write(&e, args, None),
        }
    }

    fn write(&self, e: &Engine, args: args::WriteArgs, id: Option<String>) -> Result<u8> {
        let filter = &args.query.filter;
        #[cfg(target_os = "linux")]
        if !args.no_auto_mount && !e.host.is_demo() {
            let action = write_action(&e.local_state(), id)?;
            let (reply, state) =
                mount::write(&e.home, filter, self.json, action, |d| args.check(d))?;
            return self.report(reply, Some(&state));
        }
        let state = e.query(filter)?;
        let action = write_action(&state, id)?;
        let d = match state.devices.as_slice() {
            [] => anyhow::bail!(
                "未检测到 Horco V208 烧录器主机，请检查 USB 和配置盘。{}",
                state.warning
            ),
            [only] => only,
            _ => anyhow::bail!(
                "发现多支探针，请先用 dap status 核对，再用 --busid、--serial 等条件指定一台。"
            ),
        };
        args.check(d)?;
        let mut reply = e.switch(filter, d, action)?;
        let updated = if self.json {
            match e.query(filter) {
                Ok(s) => Some(s),
                Err(err) => {
                    reply.message.push_str(&format!(" 未能刷新状态。{err:#}"));
                    None
                }
            }
        } else {
            None
        };
        self.report(reply, updated.as_ref())
    }
}

fn write_action(state: &State, id: Option<String>) -> Result<Action> {
    let Some(id) = id else {
        return Ok(Action::Undo);
    };
    ensure!(
        !state.profiles.is_empty(),
        "{} {}",
        profiles::EMPTY,
        state.warning
    );
    Ok(Action::SetById(
        profiles::choose(&state.profiles, &id)?.clone(),
        id,
    ))
}

impl args::WriteArgs {
    fn check(&self, d: &Device) -> Result<()> {
        ensure!(d.ready, "{}", d.issue);
        if let Some(expected) = self.expect.as_deref() {
            ensure!(
                d.address == expected,
                "当前地址为 {}，与预期 {} 不符，已取消。",
                d.address,
                expected
            );
        }
        if let Some(rate) = self.expect_rate.as_deref() {
            ensure!(
                d.rate == rate,
                "当前速率为 {}，与预期 {} 不符，已取消。",
                d.rate,
                rate
            );
        }
        Ok(())
    }
}

fn show(e: &Engine, state: &State) {
    use anstream::println;
    let note = if e.host.is_demo() {
        "不会访问 USB"
    } else {
        "配套固件可自动生效，其他情况请按提示重新插拔"
    };
    println!(
        "{HEADING}DAPLink{HEADING:#}  ·  {}  ·  {note}\n",
        e.host.label()
    );
    if state.devices.is_empty() && state.warning.is_empty() {
        println!("  {WARNING}暂未发现 Horco V208。请检查烧录器主机和配置盘。{WARNING:#}");
    }
    for (i, d) in state.devices.iter().enumerate() {
        let (id, style) = if d.profile_matches.is_empty() {
            ("未匹配".to_owned(), WARNING)
        } else {
            (
                d.profile_matches
                    .iter()
                    .map(|m| format!("{}/{} #{}", m.source.namespace(), m.id, m.index))
                    .collect::<Vec<_>>()
                    .join("、"),
                SUCCESS,
            )
        };
        let bus = if d.usb.bus_id.is_empty() {
            "?"
        } else {
            &d.usb.bus_id
        };
        println!(
            "  {HEADING}烧录器主机 {}  Bus {}{HEADING:#}  {style}{id}{style:#}  {}  {}  模式 {}",
            i + 1,
            clean(bus),
            clean(&d.address),
            clean(&d.rate),
            d.mode_label()
        );
        println!(
            "     {}:{}  SN {}  {}",
            d.usb.vid,
            d.usb.pid,
            d.usb.serial,
            clean(&d.drive)
        );
        if !d.issue.is_empty() {
            println!("     {WARNING}{}{WARNING:#}", clean(&d.issue));
        }
        if let Some(undo) = d.undo_label() {
            println!("     {ACCENT}可撤销至{ACCENT:#} {undo}");
        }
    }
    if !state.warning.is_empty() {
        println!("  {WARNING}{}{WARNING:#}", clean(&state.warning));
    }
    if state.profiles.is_empty() {
        println!("  {}", profiles::EMPTY);
    } else {
        // IDs are ASCII. Pad the text before adding any terminal styling.
        let heading = "Profile ID";
        let width = state
            .profiles
            .iter()
            .map(|p| p.qualified_id().len())
            .max()
            .unwrap_or_default()
            .max(heading.len());
        println!("\n  {HEADING}{heading:width$}  序号  无线地址  速率  名称与说明{HEADING:#}");
        for p in &state.profiles {
            let current = state.devices.iter().any(|d| d.matches(p));
            let style = if current { SUCCESS } else { ACCENT };
            let rate = p.fixed_rate().unwrap_or("keep");
            let description = if p.description.is_empty() {
                String::new()
            } else {
                format!("  ·  {}", p.description)
            };
            println!(
                "  {style}{:width$}{style:#}  {:>4}  {}  {rate:<4}  {}{description}{}",
                p.qualified_id(),
                p.index,
                p.address,
                p.name,
                if current { "  当前" } else { "" }
            );
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn automatic_set_rejects_invalid_profiles_before_accessing_a_volume() -> Result<()> {
        struct NoVolumes;
        impl Host for NoVolumes {
            fn label(&self) -> &'static str {
                "test"
            }
            fn scan(&self) -> Result<Vec<crate::files::Port>> {
                anyhow::bail!("manual scan")
            }
        }
        let temp = tempfile::tempdir()?;
        Demo::create(temp.path())?;
        for (argv, expected) in [
            (vec!["set", "missing"], "找不到指定的 profile ID"),
            (vec!["set", "missing", "--no-auto-mount"], "manual scan"),
        ] {
            let (opts, cmd) = Cli::try_parse_from(argv)?.resolve()?;
            let err = opts
                .execute(cmd, temp.path().join("state"), &NoVolumes)
                .unwrap_err();
            assert!(err.to_string().contains(expected), "{err:#}");
        }
        Ok(())
    }

    #[test]
    fn unmount_failure_is_a_command_failure_even_after_a_verified_write() -> Result<()> {
        for argv in [vec!["undo"], vec!["set", "central", "--json"]] {
            let (opts, _) = Cli::try_parse_from(argv)?.resolve()?;
            let outcome = Outcome {
                changed: true,
                replug: true,
                unmount_failed: true,
                message: "已写入并校验。卸载失败，请勿拔线。".into(),
            };
            assert_eq!(opts.report(outcome, Some(&State::default()))?, 2);
        }
        Ok(())
    }
}
