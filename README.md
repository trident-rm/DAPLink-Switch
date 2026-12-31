<h1 align="center">
  <img src="docs/icon.png" width="64" height="64" alt=""><br>
  DAPLink Switch
</h1>

<p align="center">
  用 Rust 编写的 Horco CMSIS-DAP V208 烧录器主机配置切换工具<br>
  <code>Windows</code>　<code>WSL 2</code>　<code>Linux</code>　<code>macOS</code>
</p>

## 安装

> [!NOTE]
> 本文介绍当前源码。Linux 和 WSL 2 的 TUI 自动挂卸功能可按[方法三](#方法三)安装，v3.2.0 发布包仍需手动挂卸。安装后用 `dap tui --help` 查看是否支持 `--no-auto-mount`。各平台共用同一种 [TOML 配置格式](docs/reference.md#自定义-profile)。

**从 v3.2.0 起**，用 `dap set` 或 TUI 应用 profile 时，即使地址和速率已匹配，也会将 `usb` 或 `slave` 切换为 `master`。要恢复原模式，请在重新插拔前运行 `dap undo` 或在 TUI 按 **U**。

**从 v3.0.x 升级**时，请先运行 `dap sync` 获取团队配置。使用 JSON 的脚本需将 `BuiltIn` 改为读取 `Source`，将 `ProfileId` 改为读取 `ProfileMatches` 数组。详见[脚本迁移说明](docs/profile-sync.md#脚本与-json)。

### 方法一

从 [Release](https://github.com/trident-rm/DAPLink-Switch/releases/latest) 下载对应平台的 ZIP，按同页的 `SHA256SUMS.txt` 核对文件后完整解压。Windows 可双击 `dap.exe` 进入终端界面，或在 PowerShell 中运行 `.\dap.exe tui`。Linux、WSL 2 和 macOS 在解压目录运行 `./dap tui`。

### 方法二

也可以用 Cargo 安装指定版本。

```sh
cargo install --git https://github.com/trident-rm/DAPLink-Switch.git --tag v3.2.0 --locked --config net.git-fetch-with-cli=true
```

### 方法三

从当前源码安装。克隆本仓库到本地后签出到需要的版本，在仓库根目录运行 `cargo install --path . --locked`。

### 卸载

通过 Cargo 安装的版本可运行 `cargo uninstall daplink-switch` 卸载。便携版直接删除解压目录即可。两种方式都会保留[本地配置和备份](docs/reference.md#本地数据)。

## 首次获取团队配置

运行 `dap sync` 或在 TUI 按 **S**，即可从 [DAPLink 共享配置 #1](https://github.com/trident-rm/DAPLink-Switch/issues/1) 获取清单。无需登录 GitHub 或连接探针。正常使用时没有内置项，升级后原有的手写项会[自动迁移](docs/reference.md#本地数据)，团队清单需要首次同步。

```sh
dap sync --dry-run
dap sync
dap list
```

**连不上 GitHub 或遇到限流时**，TUI 会显示订阅的 Issue 链接。打开链接，点击「共享 Profile」下方 TOML 代码块右上角的复制按钮，回到引导页粘贴即可。未自动导入时按 **F2**。也可在 TUI 主界面按 **P** 直接进入引导页。

命令行可用 `dap sync --stdin < profiles.toml` [离线导入](docs/reference.md#手动导入)。同步和导入都会替换整份共享清单，不写入探针。断网时仍可使用上次保存的清单。用 `dap sync --rollback` 恢复上一版，`dap config` 查看订阅源、更新方式、时间和各文件用途。

## 试用终端界面

在终端运行 `dap` 或 `dap tui`。**没有连接 Horco 时也可以浏览本地 profile。** 界面约每 2 秒检测设备和本地清单，按 **R** 可立即重读设备配置。接入设备后无需重启程序。

运行 `dap tui --demo-multi` 试一遍切换和撤销。按两次 **Tab** 选中第二台模拟烧录器主机（Bus 1-2），再按 **↓** 预览 Trident。对照「当前」和「目标」两行，模式将从 `usb` 变为 `master`，速率从 `500K` 变为 `2M`，地址保持 `1af12ab4`。此时还没有写入。

![80×24 终端中的双机演示。选中 Bus 1-2，预览应用 Trident 时的模式和速率变化。](docs/tui.png)

按 **Enter** 应用，再按 **U** 恢复 `usb` 和 `500K`。演示只修改临时副本，不访问真实 USB 设备。更多按键见[交互界面](docs/reference.md#交互界面)。

## Linux 和 WSL 2

WSL 2 只需安装 Linux 版。先在 Windows 用 `usbipd` [转发 USB 设备](docs/reference.md#wsl-2-转发-usb-设备)，再在 WSL 中操作。普通 Linux 直接接入设备即可。

1. 运行 `dap` 或 `dap tui`。启动时和接入新设备时，TUI 默认逐台挂载配置盘，读完立即卸载。浏览时显示上次读取的值，按 **R** 逐台重读。需要授权时按系统 `sudo` 提示操作，取消后可按 **R** 重试。
2. 停止调试、烧录和串口通信。核对 Bus ID 和序列号，按 **Enter** 应用选中的 profile。程序只挂载目标盘，写入并回读校验后立即卸载。重新插拔前仍可按 **U** 撤销。
3. **看到「配置盘已卸载」就能手动重新插拔，无需退出 TUI。** 也可以按 **Tab** 操作下一台。每次重新接入都会重新读盘，清空该台的旧预览和撤销状态。

**卸载失败时请勿拔线。** 解除占用后按 **R** 重试卸载，程序不会重复写入。若显示「由原工具卸载」，请用原工具卸载已有挂载。

用 `dap tui --no-auto-mount` 或 `dap --no-auto-mount` 关闭本次 TUI 的自动挂卸和残留清理。独立的 `status`、`list`、`set` 和 `undo` 命令仍需已挂载的配置盘。重新插拔后，WSL 需重新转发 USB。手动命令和意外拔线处理见[配置盘挂载说明](docs/reference.md#linux-和-wsl-2-挂载配置盘)。

## 应用 profile

一份 profile 指定目标地址和无线速率。先停止调试、烧录和串口通信，运行 `dap status` 查看当前模式、配置和各项来源。只有一台烧录器主机且 ID 唯一时，可直接运行 `dap set central`。同名时用 `dap set shared/central` 或 `dap set local/central` 限定来源。同一来源仍有重名时，在 TUI 中逐行选择。

> [!IMPORTANT]
> **应用 profile 会将烧录器主机切到 `master` 模式。** 当前为 `usb` 或 `slave` 时，即使地址和速率都相同，也会写入模式。请先核对无线对端的设置。`rate = "keep"` 保留原速率，仍会切换模式。
>
> **必须手动重新插拔烧录器主机，配置才会生效。** 写入校验后按 TUI 的[三行黄色提醒（Linux 手动模式示例）](docs/replug.png)操作。Linux 和 WSL 2 等待配置盘卸载成功，macOS 先弹出配置盘。界面和 `dap status` 显示配置文件中的值，重新上电后仍需核对实际连接的目标板。

### 多台设备分别选择

只检测到一台烧录器主机时，TUI 会自动选中，包括重新插入或拔掉其他设备后只剩一台的情况。多台且尚未选中时，按 **Tab** 选择。接入新设备不会改变已有选择。

按 **↑↓** 预览 profile，核对模式、地址和速率后按 **Enter**，只写入选中的设备。手动按 **Tab** 换台会保留各台预览，自动换台会清空新选中设备的旧预览。每台设备的插拔提醒独立显示，刷新和浏览不会清除提醒。

命令行使用 `dap status` 显示的本机 Bus ID。以下示例分别给两台设备应用不同的 profile，请替换为实际位置。

```sh
dap status
dap set central --busid 1-1
dap set tele --busid 1-2
```

也可以组合 `--serial`、`--busid`、`--vid` 和 `--pid`，条件必须同时匹配唯一设备。详见[设备识别与筛选](docs/reference.md#设备识别与筛选)。

### 自定义 profile

运行 `dap config` 获取文件路径和说明。在 `~/.daplink-switch/profiles/local.toml` 中加入下面的内容，将示例地址和速率替换为目标板的实际设置。

```toml
[[profiles]]
id = "bench"
name = "调试台"
description = "实验室备用板"
address = "0123abcd"
rate = "500K"
```

保存后用 `dap list` 查看，运行 `dap set bench` 应用。配置文件由所有探针共用，编辑文件或插入设备都不会触发写入。字段规则见[自定义 profile](docs/reference.md#自定义-profile)。

## 常用命令

用 `dap --help` 查看全部命令，`dap set --help` 查看切换参数。终端默认用颜色标出当前 profile、提示和错误，可用 `--color never` 关闭。脚本请用 `--json`。

| 命令                   | 功能                                                |
| ---------------------- | --------------------------------------------------- |
| `dap` 或 `dap tui`     | 打开终端界面                                        |
| `dap tui --demo-multi` | 用两台模拟烧录器主机离线练习                        |
| `dap list`             | 查看设备与全部 profile                              |
| `dap config`           | 显示目录用途、订阅源和同步信息                      |
| `dap sync`             | 从 GitHub Issue 更新共享清单                         |
| `dap sync --stdin`     | 从管道或文件重定向离线导入共享清单                  |
| `dap sync --dry-run`   | 预览共享清单变更                                     |
| `dap sync --rollback`  | 离线恢复上一版共享清单                               |
| `dap set <ID>`         | 用 profile ID 切换配置                              |
| `dap undo`             | 重新插拔前撤销烧录器主机最近一次写入，恢复原模式    |
| `dap status --json`    | 输出设备状态，供脚本或 Agent 读取                   |

---

[命令与平台参考](docs/reference.md) · [脚本与 Agent](docs/reference.md#脚本与-agent) · [构建与测试](TEAM.md#构建与审查) · [发布流程](TEAM.md#发布流程)
