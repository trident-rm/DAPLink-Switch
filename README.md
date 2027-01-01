<h1 align="center">
  <img src="docs/icon.png" width="64" height="64" alt=""><br>
  DAPLink Switch
</h1>

<p align="center">为 Horco CMSIS-DAP V208 烧录器主机切换无线地址和速率</p>

## 安装

用 [Cargo](https://rustup.rs/) 安装 v3.7.0 正式版。搭配支持[免插拔切换](#免插拔切换)的主机固件，可在写入后自动应用配置。使用原厂固件时，请按提示手动插拔。

```sh
cargo install --git https://github.com/trident-rm/DAPLink-Switch.git --tag v3.7.0 --locked
```

<details>
<summary>免安装版（ZIP）</summary>

按系统下载，核对 [SHA256SUMS.txt](https://github.com/trident-rm/DAPLink-Switch/releases/latest/download/SHA256SUMS.txt) 后完整解压。

| 系统          | 下载                                                                                                                                                                                                                      | 在解压目录启动   |
| ------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------- |
| Windows       | [x64](https://github.com/trident-rm/DAPLink-Switch/releases/latest/download/daplink-switch-windows-x64.zip)                                                                                                               | 双击 `dap.exe`   |
| Linux / WSL 2 | [x64](https://github.com/trident-rm/DAPLink-Switch/releases/latest/download/daplink-switch-linux-x64.zip) · [ARM64](https://github.com/trident-rm/DAPLink-Switch/releases/latest/download/daplink-switch-linux-arm64.zip) | 运行 `./dap tui` |
| macOS         | [Apple 芯片与 Intel 通用版](https://github.com/trident-rm/DAPLink-Switch/releases/latest/download/daplink-switch-macos-universal.zip)                                                                                     | 运行 `./dap tui` |

Linux 可用 `uname -m` 查看架构，`x86_64` 选 x64，`aarch64` 选 ARM64。Windows 版未签名，macOS 版未经 Apple 公证。

</details>

## 使用

启动终端界面（TUI）：

```sh
dap
```

*勿使用 `sudo`。*

### 第一次切换

Linux 和 WSL 2 的 TUI、[`dap set` 和 `dap undo`](docs/reference.md#set-和-undo-默认按需挂载) 默认按需挂载，读写后立即卸载本次临时挂载的盘。需要授权时按 `sudo` 提示操作。WSL 2 每次接入都需用户自行[转发 USB 设备](docs/reference.md#wsl-2-转发-usb-设备)。

1. 点击底栏「同步」或**按 S** 同步团队配置。同步失败时可[手动导入](docs/reference.md#手动导入)。
2. 接入烧录器主机。多台时在主机列表内滚动滚轮、单击主机行或按 **Tab** 选机，核对 `›` 所指的 Bus ID 和序列号。
3. 在配置列表内滚动滚轮或按 **↑ / ↓** 预览，核对「当前」和「目标」的模式、地址和速率。写入会将模式设为 `master`，`keep` 只保留原速率。
4. 停止调试、烧录和串口通信。**单击配置行会直接写入该行，无需再次确认。** 也可按 **Enter** 写入预览的目标。同一次 USB 连接内，可点击「撤销」或按 **U** 恢复上一次写入前的配置。

鼠标默认开启。悬停时的浅绿色高亮只提示可点击，不改变选择或预览。需要用终端框选文字时，可用 `dap tui --no-mouse` 关闭鼠标操作。

在设备详情或挂载提示中点击「复制挂载点」或按 **C**，即可[复制完整路径](docs/reference.md#复制挂载点)。有多个路径时，先按 ↑ / ↓ 选择，再按 Enter 复制。复制不会挂载或卸载配置盘。

#### 写入或撤销后

**「已写入并校验」只确认配置文件写入成功。** 看到「主机已热切换」或「主机已重启」时，无需手动插拔。原厂固件或自动生效未确认时，请暂停烧录，按对应主机的提示操作。

若提示「卸载失败」，即使热切换成功也**请勿拔线**。

| 系统或提示            | 需要手动插拔时的操作                                    |
| --------------------- | ------------------------------------------------------- |
| Windows               | 直接重新插拔                                            |
| macOS                 | 若配置盘仍挂载，先在访达中弹出，再重新插拔              |
| Linux「配置盘已卸载」 | 直接重新插拔，无需退出 TUI                              |
| Linux「由原工具卸载」 | 用原工具卸载配置盘，成功后再拔线                        |
| Linux「卸载失败」     | **请勿拔线**。解除占用后按 **R** 重试卸载，不会重复写入 |

烧录前请核对实际连接的目标板 UID。按 **Q** 退出 TUI。

<details>
<summary>查看双机预览和原厂固件的插拔提示（示例数据）</summary>

按 Enter 将把 Bus 1-2 的模式从 `usb` 改为 `master`，速率从 `500K` 改为 `2M`。Bus 1-1 不受影响。

![写入前对照当前值和目标值](docs/tui.png)

![写入后看对应主机的卸载结果和插拔提示](docs/replug.png)

</details>

### 免插拔切换

Windows、Linux 和 macOS 上的免插拔切换需要支持此功能的 `dap`、[配套主机固件](firmware/README.md#更新主机固件)和 USB 接口 0 的访问权限。从机和目标板无需升级。

- **热切换**。主机运行参数与原配置一致、保持 `master` 模式和原速率、只换地址时，程序请求热切换。成功后仍可撤销。
- **软件重启**。其他变更需要重启。重连后，程序核对运行参数和配置文件，旧连接的撤销记录失效。Linux 默认只自动卸载自己临时挂载的盘，遇到[已有挂载](docs/reference.md#linux-和-wsl-2-挂载配置盘)时会提示手动处理。

**HS 实测通过。** 改地址前主机已连上原地址的从机，改地址后无需插拔 USB 即可连上新地址的从机。两次连接时，配对的两台烧录器呼吸灯均同步亮起。详见[实机验证记录](firmware/README.md#实机验证记录)。

## 参考

[按键与命令](docs/reference.md) · [个人配置](docs/reference.md#自定义-profile) · [挂载与排障](docs/reference.md#linux-和-wsl-2-挂载配置盘) · [安装与卸载](docs/reference.md#安装与卸载) · [脚本](docs/reference.md#脚本与-agent) · [构建与维护](TEAM.md)
