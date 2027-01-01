# 构建与维护

[安装与首次切换](README.md) · [命令与脚本](docs/reference.md) · [发布流程](#发布流程)

```sh
git clone https://github.com/trident-rm/DAPLink-Switch.git
cd DAPLink-Switch
```

进入仓库后，rustup 按 [rust-toolchain.toml](rust-toolchain.toml) 选用 stable 工具链，包含 rustfmt 和 Clippy。

- `main` 用于日常开发。团队安装按版本标签固定。WSL 2 使用 Linux 版，用 `dap config` 定位[自定义 profile](docs/reference.md#自定义-profile)。
- 团队维护[公开 Issue #1](https://github.com/trident-rm/DAPLink-Switch/issues/1) 正文中唯一的 TOML 清单。请勿提交真实设备配置、备份、个人路径或预编译程序。
- 仓库包含 Rust 工具、[固件扩展和构建脚本](firmware/README.md)、文档和测试。原厂镜像和生成的固件不提交。

配置迁移、命令行变更和验收场景见 [Profile 共享与同步设计](docs/profile-sync.md)。运行 `dap sync --dry-run` 可以检查已发布的 Issue 内容，不修改缓存。

## 构建与审查

推送到 `main` 或向 `main` 提交 PR 时，[ci.yml](.github/workflows/ci.yml) 在 Linux、Windows 和 macOS 上运行 Clippy、单元测试和离线切换测试。Linux 和 macOS 还会在伪终端中验证按键、悬停高亮、滚轮选机与预览、单击写入与撤销、`--no-mouse` 以及退出时恢复终端。Linux 另行检查格式、[Cargo.toml](Cargo.toml) 声明的最低支持版本、发布脚本和固件工具。

`--demo` 和 `--demo-multi` 仅供维护者调试和 CI 验收发行程序。它们在临时目录中运行，不接触真实 USB 或用户配置，界面明确标记为离线演示。请勿在用户文档、命令帮助或发行说明中介绍这两个参数。

```sh
cargo fmt --all --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo run --release --locked -- --demo set central --json
cargo run --release --locked -- --demo-multi set trident --busid 1-2 --expect-rate 500K --json
```

在 Linux 或 macOS 上，构建完成后可单独运行终端测试。

```sh
uv run --locked tests/tui_smoke.py target/release/dap
```

最低版本的安装和测试命令见 [CI 的 checks 任务](.github/workflows/ci.yml)。根目录的 `pyproject.toml` 指定 Python 3.12 和固件依赖。修改依赖后运行 `uv lock` 并提交 `uv.lock`。发布脚本还会调用 Git 和 Cargo。

```sh
uv run --locked python -m unittest discover -s tests
```

自动化测试只使用临时配置和模拟设备。实机验收时，Windows 双击 `dap.exe`，其他平台运行 `./dap tui`。先不连接探针，确认可以浏览 profile。接入后查看自动检测结果，再按 R 验证手动刷新。只有一台时应自动选中，接入第二台后保持选择。按 Tab 切换并为各台选择不同的预览。拔出选中设备后，确认剩下的一台自动选中且旧预览已清除。单台重新插入时无需按 Tab。

核对每台烧录器主机的模式、地址和速率。分别从 `usb` 和 `slave` 应用相同地址和速率的 profile，确认只将模式改为 `master`。使用原厂固件时，在同一次连接中撤销并检查原模式，确认插拔提示随设备切换，刷新时保留，重新插拔后清除。使用配套固件时，验证同速率切换地址可撤销，重启后旧记录失效。最后核对无线目标。

Linux 挂载测试使用临时的 sysfs、挂载表、本机登记和模拟命令，不会调用 `sudo`。用模拟测试覆盖意外拔出、原位置重连、换口、设备号复用、跳过自动清理和失败回滚。按[配置盘挂载说明](docs/reference.md#linux-和-wsl-2-挂载配置盘)做实机验收时，检查以下场景。

- 未挂载时，`dap status --json` 只给出提示。分别在启动 `dap` 前和启动 `dap tui` 后接入探针，确认逐台读完即卸。若出现 sudo 提示，取消后等待两次刷新，确认没有再次提示，按 R 重试。核对授权后界面和按键恢复正常。
- 空闲、切换设备、预览和更新本地清单时，确认没有重复挂卸。按 R 应逐台重读。用其他工具修改配置后尝试应用原预览，确认程序停止写入并显示新值。快速拔插同口同序列号设备，确认旧预览、撤销和插拔提醒都已清除。
- 单击配置、Enter 和 U 都只操作目标盘。原厂固件和成功的热切换每次临时挂卸一次。软件重启前卸载旧盘，重连后按需挂载新盘进行复核，读完立即卸载。核对挂载表和本机登记。用 Q、Esc 和 Ctrl+C 分别验证正常退出不重复挂卸。
- 模拟盘忙，确认写入结果和卸载失败提示同时可见，只有该台被锁定。解除占用后按 R，确认只重试该台卸载，没有再次写入。仍然占用时退出，核对退出码 2、失败明细和其他盘的卸载结果。
- 用 `dap tui --no-auto-mount` 和 `dap --no-auto-mount` 检查关闭自动管理的行为。在另一个终端运行 `dap mount`，确认能自动发现已挂载设备。再启动默认 TUI，验证已有挂载可热切换，需重启时提示手动处理，退出后挂载仍保留。
- 在未挂载的盘上用 `dap set` 和 `dap undo` 验证按需挂卸。在已有挂载上验证默认只允许热切换，改用 `--no-auto-mount` 验证主动重启与挂载恢复。一台已挂载、另一台未挂载时，默认命令应要求唯一筛选。
- 用 `--json` 验证正常卸载后仍返回目标配置、空 `Drive` 和 `MountStatus=unmounted`。模拟写入成功但盘忙，核对退出码 2、`Ok=false`、`Changed=true`、`MountStatus=unmount_failed` 和单独卸载提示。
- 多支探针用 `--busid`、`--serial` 等条件唯一选择挂载对象。重复挂载应复用现有盘。由其他工具挂载的盘不可由 `dap unmount` 卸载。
- 用 `dap tui --demo-multi` 核对两支同号模拟探针的选择、切换和撤销互不影响。实机验收时，先确认总线位置，分别测试地址变化、速率变化以及 `keep`。核对 `2M` 与 `125K` 互切后的文件长度、其他字段和注释。
- 在同一次 USB 连接中验证 `undo`。重新插拔后检查旧记录不能撤销。WSL 2 需再次转发和挂载后检查。确认配置和各台设备的备份位于当前用户的 `~/.daplink-switch/`。

| 模块 | 职责 |
| --- | --- |
| `src/config.rs`、`src/files.rs` | 字节级解析、文件访问、锁和备份 |
| `src/engine.rs`、`src/profiles.rs` | TOML 校验、profile 匹配、应用和撤销 |
| `src/profiles/` | 本地配置迁移、共享清单获取、缓存与回滚、离线演示数据 |
| `src/usb.rs` | USB 身份、设备筛选和备份目录命名 |
| `src/control.rs`、`src/control/unix.rs`、`src/windows/control.rs` | 热切换和重启协议、USB 管理接口、回执和重连校验 |
| `src/windows.rs` | Windows 配置盘与烧录器主机的 USB 身份识别、写入互斥 |
| `src/linux.rs`、`src/linux/` | Linux 与 WSL 2 的 USB 身份识别、配置盘挂卸、登记、授权、TUI 与 CLI 按需挂卸和残留清理 |
| `src/macos.rs` | macOS 挂载盘识别和 IOKit |
| `src/cli/args.rs`、`src/cli.rs` | clap 参数解析、命令行与 JSON 输出 |
| `src/tui.rs`、`src/tui/` | 终端事件、后台检测和写入、逐台预览和渲染 |

## 发布流程

**维护者在本地更新版本并推送一个 `vX.Y.Z` 标签，GitHub Actions 自动发布正式版。** 标签可以指向任意分支的提交。请先确认该提交包含两个工作流、发布脚本和要交付的代码。

### 在本地准备并推送标签

以 `3.6.0` 为例，实际操作时替换为要发布的新版本。

1. 将 `Cargo.toml` 中的 `[package].version` 改为 `3.6.0`，运行 `cargo check` 同步 `Cargo.lock`。检查锁文件差异，避免带入无关的依赖升级。
2. 将 [README](README.md) 的 Cargo 安装示例同步到 `--tag v3.6.0`，按新版本实际支持的功能更新免插拔和升级说明。ZIP 下载链接始终指向最新正式版。完成[本地检查](#构建与审查)并核对改动。
3. 用下列命令预检标签、提交版本变更并对该提交打标签。确认 `git status --short` 输出为空后再推送。

```sh
uv run --locked scripts/release.py check v3.6.0
git add Cargo.toml Cargo.lock README.md TEAM.md
git commit -m "release: prepare v3.6.0"
git status --short
git tag v3.6.0 HEAD
git push origin refs/tags/v3.6.0
```

### 自动检查与发布

1. [release.yml](.github/workflows/release.yml) 监听 `v*` 标签推送。[发布脚本](scripts/release.py) 检查标签为 `vX.Y.Z`，去掉 `v` 后必须与该提交的 `Cargo.toml` 版本完全一致。格式错误、预发布后缀、构建元数据和版本不符都会使检查失败。
2. 对标签提交复用完整 CI。Windows 任务上传通过离线测试的 `dap.exe`。Linux 在两个架构上分别构建并测试静态程序。macOS 合并两个架构的程序，完成临时签名并校验。
3. 打包时检查各平台程序齐全且非空。每个 ZIP 都包含使用说明、平台参考、固件指南、第三方声明和记录标签及提交号的 `VERSION.txt`。包内 README 由 [通用模板](scripts/portable.md.in) 和 [各平台的启动及插拔说明](scripts/portable.toml) 生成，与仓库首页分开维护。
4. 仅 `publish` 任务获得 `contents: write`。它复核 SHA-256 和远端标签指向，确认没有同名 Release 或草稿后，用仓库自带的 `GITHUB_TOKEN` 创建正式版并自动生成发布说明。

| 发布附件 | 内容 |
| --- | --- |
| `daplink-switch-windows-x64.zip` | `dap.exe`，未签名 |
| `daplink-switch-linux-x64.zip` | Linux / WSL 2 x86_64 静态程序 |
| `daplink-switch-linux-arm64.zip` | Linux / WSL 2 ARM64 静态程序 |
| `daplink-switch-macos-universal.zip` | Intel 和 Apple 芯片通用版，未经 Apple 公证 |
| `SHA256SUMS.txt` | 以上四个 ZIP 的 SHA-256 |

### 验收与失败处理

- 在 [Actions](https://github.com/trident-rm/DAPLink-Switch/actions/workflows/release.yml) 查看本次运行。发布后核对 [Releases](https://github.com/trident-rm/DAPLink-Switch/releases) 中的标签、五个附件和包内 `VERSION.txt`。下载全部附件到同一目录，Linux 运行 `sha256sum -c SHA256SUMS.txt`，macOS 运行 `shasum -a 256 -c SHA256SUMS.txt`。Windows 可用 `Get-FileHash -Algorithm SHA256 *.zip` 逐项比对。
- 解压对应平台的包，用 `./dap --version` 和 `./dap --demo set central --json` 核对版本和离线切换。Windows 将 `./dap` 换成 `.\dap.exe`。
- 网络或运行器临时故障时，确认标签未移动、没有同名 Release 或草稿，再从 Actions 重跑失败的任务。上传中断若留下草稿，先人工核对并处理草稿。
- 标签写错时推送与版本匹配的新标签。若需修改代码或已经发布，修复后递增版本并推送新标签。保留已发布的标签和附件，工作流不会覆盖它们。

## 2.2.0 验证记录

- Windows x64 通过 14 项单元测试和 5 项命令行测试。两个 EXE 均通过模拟设备的启动、切换、撤销和关闭测试。
- Linux x64 在隔离虚拟机中通过 18 项单元测试和离线命令行测试。WSL 互操作使用模拟辅助程序验证同版本调用和版本不匹配时的拒绝行为。
- Linux ARM64 和 macOS（Apple 芯片与 Intel）已交叉编译。实际 WSL 互操作、Mac 真机和物理探针尚待验证。
