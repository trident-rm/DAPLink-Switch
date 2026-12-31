<h1 align="center">
  <img src="docs/icon.png" width="64" height="64" alt=""><br>
  DAPLink Switch
</h1>

<p align="center">
  在终端里为 Horco CMSIS-DAP V208 烧录器主机切换无线地址和速率<br>
  <a href="https://github.com/trident-rm/DAPLink-Switch/releases/latest">下载正式版</a> ·
  <a href="#第一次切换">第一次切换</a> ·
  <a href="docs/reference.md">命令与平台参考</a>
</p>

## 下载并打开

选择运行程序的系统，下载 ZIP，按 [SHA256SUMS.txt](https://github.com/trident-rm/DAPLink-Switch/releases/latest/download/SHA256SUMS.txt) 核对后完整解压。无需安装 Rust。

| 系统 | 下载 | 如何打开终端界面（TUI） |
| --- | --- | --- |
| Windows x64 | [Windows x64](https://github.com/trident-rm/DAPLink-Switch/releases/latest/download/daplink-switch-windows-x64.zip) | 双击 `dap.exe` |
| Linux / WSL 2 | [x64](https://github.com/trident-rm/DAPLink-Switch/releases/latest/download/daplink-switch-linux-x64.zip) · [ARM64](https://github.com/trident-rm/DAPLink-Switch/releases/latest/download/daplink-switch-linux-arm64.zip) | 在解压目录运行 `./dap tui`。WSL 2 先从 Windows [转发 USB 设备](docs/reference.md#wsl-2-转发-usb-设备) |
| macOS | [Apple 芯片与 Intel 通用版](https://github.com/trident-rm/DAPLink-Switch/releases/latest/download/daplink-switch-macos-universal.zip) | 在解压目录运行 `./dap tui` |

Linux 和 WSL 2 可用 `uname -m` 查看架构。`x86_64` 选 x64，`aarch64` 选 ARM64。Windows 程序未签名，macOS 程序未经 Apple 公证。

## 第一次切换

1. **按 S 获取团队配置。** 首次使用时列表为空。同步后，每条配置（profile）对应一个无线地址和速率。没有连接设备也能同步和浏览，下次离线可用上次的清单。
2. **接入烧录器主机。** 只有一台时自动选中。多台时按 **Tab** 换台，对照上方的 `›`、Bus ID 和序列号，确认要修改哪一台。Linux 和 WSL 2 如需授权，请按系统 `sudo` 提示操作。
3. **按 ↑ / ↓ 预览。** 对照「当前」和「目标」两行，核对模式、地址和速率。即使地址和速率相同，应用配置也会将 `usb` 或 `slave` 切换为 `master`。`keep` 只保留原速率。
4. **停止调试、烧录和串口通信，再按 Enter 写入。** 只会修改选中的主机。等到显示「已写入并校验」，再按下表操作。选错了可在拔线前按 **U** 撤销本次连接中的最近一次写入。

### 什么时候可以拔线

**必须手动重新插拔烧录器主机，配置才会生效。** 先看界面中对应 Bus 的黄色提醒。重新上电后，请核对实际连接的目标板。

| 系统或界面提示 | 写入或撤销成功后的操作 |
| --- | --- |
| Windows | 直接重新插拔 |
| Linux / WSL 2 显示「配置盘已卸载」 | 直接重新插拔，无需退出 TUI。WSL 2 重新接入后需再次转发 USB |
| Linux / WSL 2 显示「由原工具卸载」 | 用原来挂载配置盘的工具卸载，成功后再拔线 |
| Linux / WSL 2 显示「卸载失败」 | **请勿拔线**。解除占用后按 **R** 重试卸载，不会重复写入 |
| macOS | 先在访达中弹出配置盘，再重新插拔 |

### 看懂预览

下图使用示例数据。当前选中 **Bus 1-2**，按 Enter 将把模式从 `usb` 改为 `master`、速率从 `500K` 改为 `2M`，地址保持 `1af12ab4`。Bus 1-1 不受影响。

![Linux 终端界面的双机预览，当前行与目标行上下对齐](docs/tui.png)

[查看写入成功后的插拔提醒](docs/replug.png) · [全部按键与多台设备操作](docs/reference.md#交互界面)

## 常见问题

**同步失败怎么办？** 按 **P** 打开导入页。若同步失败后已显示导入页，直接打开页面给出的 [Issue 链接](https://github.com/trident-rm/DAPLink-Switch/issues/1)，复制完整 TOML 代码块并粘贴回终端。未自动导入时按 **F2**，成功后按 **Enter** 返回。[手动导入](docs/reference.md#手动导入)会替换共享清单，个人配置请放在[本地清单](docs/reference.md#自定义-profile)。

**为什么不能直接按 Enter？** 界面初始高亮的是匹配项。请先用方向键明确选择一条配置，确认出现「目标」行。重新插拔后，旧预览和撤销记录会失效。

**为什么 Linux 能显示设备，配置盘却没挂载？** 从 v3.3.0 起，Linux 和 WSL 2 的 TUI 默认在接入时读一次，读完立即卸载。空闲时显示上次读取的值，按 **R** 可逐台重读。写入和撤销只挂载目标盘，用完即卸。需要自己管理挂载时，运行 `./dap tui --no-auto-mount`。[查看挂载与排障说明](docs/reference.md#linux-和-wsl-2-挂载配置盘)

**如何退出？** 在主界面按 **Q**、**Esc** 或 **Ctrl+C**。切换下一台只需按 **Tab**。

## 命令行与安装选项

便携版在解压目录运行。以下命令中的 `dap`，在 PowerShell 中换成 `.\dap.exe`，在 Linux、WSL 2 或 macOS 中换成 `./dap`。

| 命令 | 用途 |
| --- | --- |
| `dap tui` | 打开终端界面，交互终端中也可直接运行 `dap` |
| `dap config` | 查看个人配置、共享缓存和备份的路径 |
| `dap sync` | 更新共享清单。[预览、离线导入和回滚](docs/reference.md#共享同步) |
| `dap status` | 列出设备和配置，别名为 `dap list` |
| `dap set <ID>` / `dap undo` | [写入或撤销](docs/reference.md#写入与撤销)，多台时需[唯一指定设备](docs/reference.md#设备识别与筛选) |
| `dap status --json` | [供脚本或 Agent 读取](docs/reference.md#脚本与-agent) |

Linux 和 WSL 2 的独立命令不会自动挂卸。未挂载时仍能查看本地清单，读取设备配置、写入和撤销前需[先挂载配置盘](docs/reference.md#手动挂卸和非交互命令)。

### 用 Cargo 安装

安装指定版本后，用 `dap --version` 核对版本号。

```sh
cargo install --git https://github.com/trident-rm/DAPLink-Switch.git --tag v3.3.0 --locked --config net.git-fetch-with-cli=true
```

从本地源码安装，在仓库根目录运行 `cargo install --path . --locked`。卸载时运行 `cargo uninstall daplink-switch`。便携版直接删除解压目录。两种方式都会保留[本地配置和备份](docs/reference.md#本地数据)。

从 v3.0.x 升级时，先按 **S** 获取团队配置。JSON 脚本需将 `BuiltIn` 改为读取 `Source`，将 `ProfileId` 改为读取 `ProfileMatches` 数组。详见[脚本迁移说明](docs/profile-sync.md#脚本与-json)。

[命令与平台参考](docs/reference.md) · [构建与测试](TEAM.md#构建与审查) · [发布流程](TEAM.md#发布流程)
