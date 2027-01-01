use super::{ACCENT, HEADING};
use crate::{config, usb::Filter};
use anyhow::{ensure, Result};
use clap::{builder::styling::Styles, Args, ColorChoice, Parser, Subcommand};
use std::io::{self, IsTerminal};

const STYLES: Styles = Styles::styled()
    .header(HEADING)
    .usage(HEADING)
    .literal(ACCENT);

#[derive(Parser)]
#[command(
    name = "dap", bin_name = "dap", display_name = "daplink-switch", no_binary_name = true,
    version = format!("{} ({})", env!("CARGO_PKG_VERSION"), std::env::consts::OS),
    about = "DAPLink Switch · Horco V208 烧录器主机配置切换",
    styles = STYLES,
    after_help = "交互终端默认打开 TUI，脚本默认查询状态。用 dap <命令> --help 查看详情。\n筛选条件须同时命中唯一设备。写入前请停止调试、烧录和串口通信。"
)]
pub struct Cli {
    /// 终端颜色
    #[arg(long, global = true, value_enum, default_value_t)]
    pub color: ColorChoice,
    /// 本次 TUI 关闭鼠标操作，保留终端原生的文本选择
    #[arg(long)]
    no_mouse: bool,
    #[command(flatten)]
    before: WriteArgs,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Args, Default)]
#[group(multiple = false)]
struct DemoArgs {
    // Test fixtures are also used to verify release binaries in CI.
    #[arg(long, hide = true)]
    demo: bool,
    #[arg(long, hide = true)]
    demo_multi: bool,
}

#[derive(Args, Default)]
pub(super) struct Output {
    /// 输出非交互 JSON
    #[arg(long)]
    json: bool,
}

#[derive(Args, Default)]
pub(super) struct SyncArgs {
    /// 从管道或文件重定向读取 UTF-8 TOML 或 Issue 正文，离线导入完整共享清单
    #[arg(long, conflicts_with = "rollback")]
    pub stdin: bool,
    /// 预览变更，不修改本地文件
    #[arg(long, conflicts_with = "rollback")]
    pub dry_run: bool,
    /// 离线恢复上一版共享配置
    #[arg(long)]
    pub rollback: bool,
    #[command(flatten)]
    output: Output,
}

#[derive(Args, Default)]
pub(super) struct Interactive {
    /// 关闭鼠标操作，保留终端原生的文本选择
    #[arg(long)]
    pub no_mouse: bool,
    /// 关闭自动挂卸和残留清理。默认按需挂载配置盘，读写后立即卸载
    #[cfg(target_os = "linux")]
    #[arg(long)]
    pub no_auto_mount: bool,
    #[command(flatten)]
    demos: DemoArgs,
    #[command(flatten)]
    pub filter: Filter,
}

#[derive(Args, Default)]
pub(super) struct Query {
    #[command(flatten)]
    output: Output,
    #[command(flatten)]
    demos: DemoArgs,
    #[command(flatten)]
    pub filter: Filter,
}

#[derive(Args, Default)]
pub(super) struct WriteArgs {
    /// 只使用已有挂载，关闭按需挂载和残留清理（TUI / set / undo）
    ///
    /// set 和 undo 将沿用手动挂载流程，软件重启前仍会尝试卸载，重连后尝试恢复挂载。
    #[cfg(target_os = "linux")]
    #[arg(long)]
    pub no_auto_mount: bool,
    #[command(flatten)]
    pub query: Query,
    /// 核对当前无线地址，8 位十六进制
    #[arg(long, value_name = "ADDRESS", value_parser = config::address, help_heading = "写入校验（set / undo）")]
    pub expect: Option<String>,
    /// 核对当前无线速率
    #[arg(long, value_name = "RATE", value_parser = config::RATES, help_heading = "写入校验（set / undo）")]
    pub expect_rate: Option<String>,
}

#[cfg(target_os = "linux")]
#[derive(Args)]
pub(super) struct MountArgs {
    #[command(flatten)]
    output: Output,
    #[command(flatten)]
    pub filter: Filter,
}

#[derive(Subcommand)]
pub(super) enum Command {
    /// 查看烧录器主机、当前模式和全部 profile
    #[command(visible_alias = "list")]
    Status(Query),
    /// 查看各目录、配置文件、订阅源和同步状态，首次创建模板
    Config(Output),
    /// 从 GitHub Issue 同步或离线导入共享 profile，不写入探针
    #[command(
        after_help = "导入会替换整个共享清单。用 dap sync --stdin --dry-run < profiles.toml 预览。\n在终端粘贴请运行 dap tui 并按 P。"
    )]
    Sync(SyncArgs),
    /// 应用 profile 并切到 master 模式，例如 dap set shared/central
    #[command(
        after_help = "支持 master、usb 和 slave。即使地址和速率相同，也会将 usb 或 slave 改为 master。\nID 重名时用 local/ 或 shared/ 限定来源，仍重名时请在 TUI 逐行选择。\n写入并校验成功后，配套固件可自动生效。Linux 和 WSL 2 默认按需挂载，完成后释放临时盘，已有挂载只请求热切换。\n若提示手动插拔，Linux 和 WSL 2 请先卸载仍挂载的配置盘，macOS 请先弹出配置盘。"
    )]
    Set {
        /// 运行 dap list 查看可用的 profile ID
        id: String,
        #[command(flatten)]
        args: WriteArgs,
    },
    /// 撤销烧录器主机本次连接中的最近一次切换，恢复原模式
    #[command(
        after_help = "热切换成功后仍可撤销。软件重启或重新插拔后，旧连接的撤销记录失效。\nLinux 和 WSL 2 默认按需挂载，完成后释放临时盘，已有挂载只请求热切换。撤销后请按提示核对生效结果。"
    )]
    Undo(WriteArgs),
    /// 终端界面，滚轮选机或预览，单击配置直接写入，也可用 Tab、↑↓ 和 Enter
    #[command(
        after_help = "未连接烧录器主机时也可浏览 profile。S 同步，P 粘贴导入，R 刷新本地列表和设备。\n只有一台时自动选中，多台时单击主机或按 Tab 选择。按 ↑↓ 预览配置。\n滚轮在主机列表中切换设备，在配置列表中切换预览。悬停只提示可点击。\n单击配置行直接写入该行，按 Enter 写入预览目标。写入时切到 master。U 撤销，Q 或 Esc 退出。\n配套固件可在写入后热切换或重启。Linux 和 WSL 2 的 TUI 对已有挂载只请求热切换。"
    )]
    Tui(Interactive),
    /// 挂载 Linux / WSL 2 配置盘，必要时先清理目标位置已登记的失效挂载
    #[cfg(target_os = "linux")]
    Mount {
        /// 本次跳过残留清理，挂载点冲突时停止
        #[arg(long)]
        no_auto_unmount: bool,
        #[command(flatten)]
        args: MountArgs,
    },
    /// 卸载 dap 的专用配置盘，或清理设备拔出后已登记的残留挂载
    #[cfg(target_os = "linux")]
    Unmount(MountArgs),
    #[command(hide = true)]
    Version,
}

// A global clap option can be overridden after the subcommand. Keep the two
// sets separate until we know no selector or precondition has been repeated.
fn merge(value: &mut Option<String>, before: Option<String>, flag: &str) -> Result<()> {
    if before.is_some() {
        ensure!(value.is_none(), "{flag} 请只指定一次。");
        *value = before;
    }
    Ok(())
}

pub(super) struct Options {
    pub json: bool,
    pub demo: bool,
    pub multi: bool,
}

impl Cli {
    pub(super) fn resolve(self) -> Result<(Options, Command)> {
        let before = self.before;
        let json = before.query.output.json;
        let mut command = self.command.unwrap_or_else(|| {
            if !json && io::stdin().is_terminal() && io::stdout().is_terminal() {
                Command::Tui(Interactive::default())
            } else {
                Command::Status(Query::default())
            }
        });
        if self.no_mouse {
            let Command::Tui(tui) = &mut command else {
                anyhow::bail!("--no-mouse 只能用于交互式 TUI。");
            };
            ensure!(!tui.no_mouse, "--no-mouse 请只指定一次。");
            tui.no_mouse = true;
        }
        #[cfg(target_os = "linux")]
        if before.no_auto_mount {
            let disabled = match &mut command {
                Command::Tui(tui) => &mut tui.no_auto_mount,
                Command::Set { args, .. } | Command::Undo(args) => &mut args.no_auto_mount,
                _ => anyhow::bail!("--no-auto-mount 只能用于 TUI、set 或 undo。"),
            };
            ensure!(!*disabled, "--no-auto-mount 请只指定一次。");
            *disabled = true;
        }
        if let Command::Set { args, .. } | Command::Undo(args) = &mut command {
            merge(&mut args.expect, before.expect, "--expect")?;
            merge(&mut args.expect_rate, before.expect_rate, "--expect-rate")?;
        } else {
            ensure!(
                before.expect.is_none() && before.expect_rate.is_none(),
                "--expect 和 --expect-rate 只能用于切换或撤销。"
            );
        }
        let (filter, demos, output) = match &mut command {
            Command::Set {
                args: WriteArgs { query, .. },
                ..
            }
            | Command::Undo(WriteArgs { query, .. })
            | Command::Status(query) => (
                Some(&mut query.filter),
                Some(&query.demos),
                Some(query.output.json),
            ),
            Command::Tui(t) => (Some(&mut t.filter), Some(&t.demos), None),
            #[cfg(target_os = "linux")]
            Command::Mount { args: m, .. } | Command::Unmount(m) => {
                (Some(&mut m.filter), None, Some(m.output.json))
            }
            Command::Config(output) => (None, None, Some(output.json)),
            Command::Sync(args) => (None, None, Some(args.output.json)),
            Command::Version => (None, None, None),
        };
        let f = before.query.filter;
        if let Some(filter) = filter {
            merge(&mut filter.serial, f.serial, "--serial")?;
            merge(&mut filter.bus_id, f.bus_id, "--busid")?;
            merge(&mut filter.vid, f.vid, "--vid")?;
            merge(&mut filter.pid, f.pid, "--pid")?;
        } else {
            ensure!(!f.active(), "该命令不支持 USB 筛选。");
        }
        ensure!(!json || output.is_some(), "该命令不支持 --json。");
        let prefix = before.query.demos;
        let demo = prefix.demo || prefix.demo_multi;
        ensure!(!demo || demos.is_some(), "该命令不支持离线演示。");
        let after = demos.is_some_and(|d| d.demo || d.demo_multi);
        ensure!(!demo || !after, "只能指定一种演示模式。");
        let opts = Options {
            json: json || output.unwrap_or_default(),
            demo: demo || after,
            multi: prefix.demo_multi || demos.is_some_and(|d| d.demo_multi),
        };
        Ok((opts, command))
    }
}

#[test]
fn mouse_capture_is_the_tui_default_only() -> Result<()> {
    for (args, disabled) in [
        (vec!["tui"], false),
        (vec!["tui", "--no-mouse"], true),
        (vec!["--no-mouse", "tui"], true),
    ] {
        let (_, Command::Tui(tui)) = Cli::try_parse_from(args)?.resolve()? else {
            panic!("expected TUI")
        };
        assert_eq!(tui.no_mouse, disabled);
    }
    assert!(Cli::try_parse_from(["--no-mouse", "status"])?
        .resolve()
        .is_err());
    assert!(Cli::try_parse_from(["status", "--no-mouse"]).is_err());
    assert!(Cli::try_parse_from(["--no-mouse", "tui", "--no-mouse"])?
        .resolve()
        .is_err());
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn automatic_mounts_default_on_for_tui_and_writes_only() -> Result<()> {
    let flag = "--no-auto-mount";
    for args in [vec!["tui"], vec!["set", "central"], vec!["undo"]] {
        let mut prefix = vec![flag];
        prefix.extend_from_slice(&args);
        let mut suffix = args.clone();
        suffix.push(flag);
        for (argv, disabled) in [(args, false), (prefix.clone(), true), (suffix, true)] {
            let (_, command) = Cli::try_parse_from(argv)?.resolve()?;
            let actual = match command {
                Command::Tui(tui) => tui.no_auto_mount,
                Command::Set { args, .. } | Command::Undo(args) => args.no_auto_mount,
                _ => panic!("expected TUI or write"),
            };
            assert_eq!(actual, disabled);
        }
        prefix.push(flag);
        assert!(Cli::try_parse_from(prefix)?.resolve().is_err());
    }
    for other in ["status", "list", "config", "sync", "mount", "unmount"] {
        assert!(Cli::try_parse_from([flag, other])?.resolve().is_err());
        assert!(Cli::try_parse_from([other, flag]).is_err());
    }
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn auto_unmount_opt_out_is_local_to_mount() -> Result<()> {
    for disabled in [false, true] {
        let mut argv = vec!["--busid", "1-1", "mount", "--serial", "0123ABCD", "--json"];
        if disabled {
            argv.push("--no-auto-unmount");
        }
        let (opts, command) = Cli::try_parse_from(argv)?.resolve()?;
        let Command::Mount {
            no_auto_unmount,
            args,
        } = command
        else {
            panic!("expected mount");
        };
        assert!(opts.json);
        assert_eq!(args.filter.bus_id.as_deref(), Some("1-1"));
        assert_eq!(args.filter.serial.as_deref(), Some("0123ABCD"));
        assert_eq!(no_auto_unmount, disabled);
    }
    for command in ["unmount", "set", "undo", "tui", "status"] {
        assert!(Cli::try_parse_from([command, "--no-auto-unmount"]).is_err());
    }
    Ok(())
}
