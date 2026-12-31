<h1 align="center">
  <img src="docs/icon.png" width="64" height="64" alt=""><br>
  DAPLink Switch
</h1>

<p align="center">
  用 Rust 编写的 Horco CMSIS-DAP V208 烧录器主机配置切换工具<br>
  <code>Windows</code>　<code>WSL 2</code>　<code>Linux</code>　<code>macOS</code>
</p>

## 免插拔切换

在 Windows、Linux 和 macOS 上，[更新电脑端烧录器固件](firmware/README.md#更新主机固件)并允许程序访问 USB 接口 0 后，切换配置可自动生效。运行参数与原配置文件一致、保持 `master` 模式和原速率、只换地址时，程序会请求无线热切换。其他变更通过软件重启生效。原厂固件仍需手动插拔。

**HS 实测通过，换地址后无需拔插 USB。** 改地址前，主机已连上原地址对应的从机。用 `dap` 改地址后，主机也能直接连上新地址对应的从机。两次连接成功时，配对的两台烧录器上的呼吸灯都同步亮起。烧录前仍需核对目标板 UID。详见[实机验证记录](firmware/README.md#实机验证记录)。

## 安装

> [!NOTE]
> 免插拔功能需要按方法三从本分支源码安装，已发布的 v3.2.0 不含该功能。安装后运行 `dap --version` 核对版本。WSL 2 使用 Linux 版，先[转发 USB 设备](docs/reference.md#wsl-2-转发-usb-设备)。各平台共用同一种 [TOML 配置格式](docs/reference.md#自定义-profile)。

**从 v3.2.0 起**，用 `dap set` 或 TUI 应用 profile 时，即使地址和速率已匹配，也会将 `usb` 或 `slave` 切换为 `master`。同一次 USB 连接内可运行 `dap undo` 或在 TUI 按 **U** 恢复原模式。软件重启或重新插拔后，旧连接的撤销记录失效。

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

在终端运行 `dap` 或 `dap tui`。**没有连接 Horco 时也可以浏览本地 profile。** 界面约每 2 秒检测设备并重读配置，按 R 可立即刷新。只要配置盘已挂载，接入设备后无需重启程序。

运行 `dap tui --demo-multi` 试一遍切换和撤销。按两次 **Tab** 选中第二台模拟烧录器主机（Bus 1-2），再按 **↓** 预览 Trident。对照「当前」和「目标」两行，模式将从 `usb` 变为 `master`，速率从 `500K` 变为 `2M`，地址保持 `1af12ab4`。此时还没有写入。

![80×24 终端中的双机演示。选中 Bus 1-2，预览应用 Trident 时的模式和速率变化。](docs/tui.png)

按 **Enter** 应用，再按 **U** 恢复 `usb` 和 `500K`。演示只修改临时副本，不访问真实 USB 设备。更多按键见[交互界面](docs/reference.md#交互界面)。

## Linux 和 WSL 2

WSL 2 只需安装 Linux 版。先在 Windows 用 `usbipd` [转发 USB 设备](docs/reference.md#wsl-2-转发-usb-设备)，再在 WSL 中操作。普通 Linux 直接接入设备即可。

1. 运行 `dap status`。若配置盘尚未挂载，运行 `dap mount`，再用 `dap status` 核对 USB 位置和序列号。
2. 停止调试、烧录和串口通信，运行 `dap tui` 选择目标。
3. 查看写入结果。若提示手动插拔，先退出界面。配置盘仍挂载时，用 `dap unmount` 卸载由 `dap` 挂载的盘，其他挂载点用原工具卸载。卸载成功后再手动重新插拔烧录器主机。

重新插拔后，在 WSL 中使用前需重新转发。若意外拔出留下旧挂载，下次 `dap mount` 会尝试清理占用目标位置、且由 `dap` v3.2.0 或更高版本登记过的残留。用 `dap mount --no-auto-unmount` 可跳过本次清理。设备已离线时也可用 `dap unmount` 清理，详见[配置盘挂载说明](docs/reference.md#linux-和-wsl-2-挂载配置盘)。

## 应用 profile

一份 profile 指定目标地址和无线速率。先停止调试、烧录和串口通信，运行 `dap status` 查看当前模式、配置和各项来源。只有一台烧录器主机且 ID 唯一时，可直接运行 `dap set central`。同名时用 `dap set shared/central` 或 `dap set local/central` 限定来源。同一来源仍有重名时，在 TUI 中逐行选择。

> [!IMPORTANT]
> **应用 profile 会将烧录器主机切到 `master` 模式。** 当前为 `usb` 或 `slave` 时，即使地址和速率都相同，也会写入模式。请先核对无线对端的设置。`rate = "keep"` 保留原速率，仍会切换模式。
>
> **「已写入并校验」只确认配置文件写入成功。** 请查看后续的热切换、重启或手动插拔提示。需要手动插拔时，TUI 会在烧录器主机和 Profile 列表之间显示[三行黄色提醒（Linux 模拟截图）](docs/replug.png)。Linux、macOS 和 WSL 2 手动插拔前先卸载或弹出仍挂载的配置盘。界面和 `dap status` 显示配置文件中的值，烧录前仍需核对实际连接的目标板。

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
