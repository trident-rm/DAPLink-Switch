# 命令与平台参考

[返回 README](../README.md)

[安装与卸载](#安装与卸载) · [鼠标与按键](#交互界面) · [同步](#共享同步) · [个人配置](#自定义-profile) · [写入与撤销](#写入与撤销) · [USB 与平台](#usb-与平台) · [脚本](#脚本与-agent)

## 安装与卸载

- 用 **Cargo** 安装或升级时，运行[仓库首页](https://github.com/trident-rm/DAPLink-Switch)的安装命令。若拉取仓库失败，可在命令末尾加 `--config net.git-fetch-with-cli=true`，改用系统 Git。
- 从**本地源码**安装时，在仓库根目录运行 `cargo install --path . --locked`。
- 使用 **ZIP** 时，完整解压后在解压目录运行程序。下文的 `dap` 在 PowerShell 中换成 `.\dap.exe`，在 Linux、WSL 2 和 macOS 中换成 `./dap`。
- **卸载**时，运行 `cargo uninstall daplink-switch` 或删除便携版解压目录。两者都会保留[配置和备份](#本地数据)。

用 `dap --version` 核对版本。若仍显示旧版，用 PowerShell 的 `Get-Command dap -All` 或其他终端的 `type -a dap` 检查命令来源。

从 v3.0.x 升级后，先在 TUI 按 **S** 同步团队配置。旧脚本请按 [JSON 字段说明](#脚本与-agent)更新。

## 交互界面

运行 `dap tui`，或在交互式终端直接运行 `dap`。Windows 也可双击 `dap.exe`。推荐使用 80 列 × 24 行或更大的窗口。较矮的窗口会缩小行距，低于 40 列 × 13 行时暂停写入。

**单击 Profile 行会直接写入该行的配置，无需再次确认。** 只想预览时，在 Profile 列表内滚动滚轮，或按 ↑ / ↓。写入前请停止调试、烧录和串口通信。

- 上方每台烧录器主机占一行。`›` 标出当前选择。多台时，滚轮向上选择上一台，向下选择下一台。也可单击主机行或按 Tab 选机。切换主机时保留各台的预览。
- 需要手动插拔或卸载失败时，USB 详情与 Profile 列表之间会出现三行黄色提醒，标明烧录器主机的 Bus ID 和操作步骤。插拔提醒按设备分别显示，浏览和刷新时保留，确认自动生效、断开或重连后清除。再次写入期间暂停显示，请勿拔出设备。
- 下方列出共享与本地 profile。「当前」标出与上次读取结果匹配的所有条目，青色背景和 `›` 标出正在浏览的一行。`2 / 12` 表示光标位于 12 项中的第 2 项。滚轮和 ↑ / ↓ 都会移动光标，更新「目标」的模式、地址和速率。目标为 `keep` 时显示设备原速率，空间足够时会标注「保持」。
- 鼠标移到可点击的主机行、Profile 行或底栏按钮时，会立即显示浅绿色背景。悬停不改变选中的主机、预览或 Enter 的写入目标。滚动滚轮或使用键盘时，悬停高亮消失，直到再次移动鼠标。
- 底部显示操作结果和快捷键。鼠标移到可用的快捷键上会高亮，点击即可执行。点击「应用」或按 Enter 写入预览中的目标。灰色项不可点击。40 列 × 13 行的窗口中，空间不足时会暂时隐藏 profile 说明行。关闭颜色后仍可通过文字和光标核对。

鼠标操作默认开启。左键在同一配置行按下和松开才会写入。按住期间发生拖动、窗口大小变化、终端报告失焦或检测到设备或清单变化时，本次点击取消。快速双击只处理一次。

终端不支持上报鼠标移动或关闭颜色时，界面不会显示悬停底色。若鼠标捕获影响终端的框选、复制或粘贴，运行 `dap --no-mouse` 或 `dap tui --no-mouse`。

| 按键 | 操作 |
| --- | --- |
| Tab | 在烧录器主机之间切换，保留各台的预览 |
| ↑ / ↓ 或 k / j | 浏览上一个或下一个 profile。选中设备后可预览模式、地址和速率变化 |
| Home / End | 选择第一个或最后一个 profile |
| Enter | 将明确选过的 profile 应用到选中的烧录器主机，模式设为 `master` |
| U | 撤销该设备在本次连接中的最近一次写入，恢复原模式 |
| C | [复制挂载点](#复制挂载点)。有多个路径时打开选择框 |
| S | 在后台同步共享清单，下载时可继续浏览当前列表 |
| P | 打开[粘贴导入页](#手动导入)，替换共享清单 |
| R | 刷新本地清单和筛选范围内的全部设备。Linux 和 WSL 2 对卸载失败的盘只重试卸载 |
| Q / Esc / Ctrl+C | 在主界面退出。Linux 和 WSL 2 会重试本次 TUI 未完成的卸载 |

界面约每 2 秒检查设备连接和本地清单。Linux 和 WSL 2 默认[按需访问配置盘](#linux-和-wsl-2-挂载配置盘)，按 **R** 主动重读。没有设备、检测失败或筛选未唯一命中时，仍可浏览本地清单。检测到只读盘或无效配置时，界面显示原因并阻止写入。

只有一台烧录器主机时自动选中，包括断开后只剩一台或重新接入一台时。多台且没有当前选择时可用滚轮、单击主机行或按 Tab 选择。新增设备不会抢走已有选择。自动换台时会清空新选中设备的旧预览，离线浏览的选择也不会带到新设备。

选中烧录器主机后，默认显示当前匹配项。应用前请核对预览中的原值和目标值。模式、地址或速率被其他程序更改，或预览中的 profile 被修改或删除时，旧预览失效。请用滚轮或方向键重新选择。

### 复制挂载点

按 **C** 或点击设备详情、挂载提示中的「复制挂载点」（窄窗口显示「复制」）。复制的是完整路径，即使界面折行或省略了部分内容，也不会带上提示文字、句末标点或额外换行。成功后按钮显示「✓ 已复制」约 2 秒。**Ctrl+C 仍用于退出主界面。**

- 只有一个路径时直接复制。挂载或卸载失败的设备即使没有出现在主机列表里，也能复制提示中的路径供人工核对。
- 有多个路径时，选择框先列出挂载异常涉及的路径，再列出当前选中主机的挂载点，相同路径只列一次。核对 Bus ID 后单击对应行，或用 ↑ / ↓ 选择并按 Enter 复制。Esc 取消。列表变化后需要重新选择。
- 复制不会访问配置盘、申请授权或触发挂卸。没有路径时隐藏按钮。Linux 和 WSL 2 默认读完即卸，显示「已卸载」时通常没有可复制的路径。

Linux 和 WSL 2 依次尝试 `wl-copy`、`xclip`、`xsel`，保留 Linux 路径。Windows 使用系统剪贴板，复制完整盘符根路径（如 `E:\`）。macOS 使用 `pbcopy`。

系统剪贴板写入失败时，程序尝试通过 OSC 52 请求终端复制，并打开「手动复制挂载点」。终端可能忽略该请求，请先粘贴核对。也可以直接框选页面中的路径，必要时用 ↑ / ↓ 滚动。此页暂停鼠标捕获，按 Esc 返回后恢复原设置。

## 帮助与终端输出

`dap --help` 列出可用命令，`dap set --help` 或 `dap help set` 查看某条命令的用法。不指定子命令时，交互终端打开 TUI，重定向输入或输出以及指定 `--json` 时查询状态。

`dap status` 用青色标出 USB 位置，绿色表示当前匹配的 profile，黄色表示未匹配或需要注意的情况。关闭颜色后仍能通过文字和 TUI 里的 `›` 光标辨认当前状态和选择。

| 选项 | 效果 |
| --- | --- |
| `--color auto` | 默认按终端能力着色，管道和重定向默认输出纯文本。设置非空环境变量 `NO_COLOR` 可关闭自动着色 |
| `--color never` | 关闭帮助、状态、TUI 和错误提示的颜色 |
| `--color always` | 强制着色，例如 `dap status --color always` |

`--json` 的结果和错误始终为纯 JSON。`dap config` 输出的路径始终不带颜色。

## 共享同步

默认订阅 [trident-rm/DAPLink-Switch#1](https://github.com/trident-rm/DAPLink-Switch/issues/1)。使用公开 GitHub Issue，无需登录、Git 或 GitHub CLI。维护者应确认能编辑正文的成员都有权发布配置。正文保留一个标记为 `toml` 的围栏代码块，内容使用下节的 `[[profiles]]` 格式。评论和其他说明不会导入。

| 操作 | 效果 |
| --- | --- |
| `dap sync --dry-run` | 联网预览新增、删除和修改，不写入本地文件 |
| `dap sync` 或 TUI 按 S | 联网获取并校验完整清单，直接替换共享缓存，远端移除的条目随之删除 |
| `dap sync --stdin` 或 TUI 按 P | [手动导入](#手动导入)完整共享清单，全程离线 |
| `dap sync --stdin --dry-run` | 从标准输入校验并预览变更，不修改本地文件 |
| `dap sync --rollback` | 离线恢复上一版共享清单，消耗这份回滚备份。设备上的写入请用 `dap undo` 撤销 |

其他命令、启动 TUI 和按 R 均不联网。同步无需连接设备，不会自动写入探针。网络错误、GitHub 限流、PR 编号、缺失或多个 TOML 块、空清单和字段错误都会停止更新。再次同步相同内容时，保留已有回滚版本。

用 `dap config` 查看完整路径、各文件用途、订阅源、更新方式、UTC 更新时间和条目数。首次执行会创建主配置与本地清单的注释模板。Windows 上 `~` 对应 `%USERPROFILE%`，WSL 使用当前发行版内的用户目录。

要订阅另一篇公开 Issue，在 `~/.daplink-switch/config.toml` 中设置仓库和正整数编号，以下为示例。

```toml
[sync]
repo = "example-team/daplink-profiles"
issue = 42
```

更换来源后，首次成功同步前仍使用旧缓存。用 `dap config` 核对订阅源和当前缓存来源。成功换源会清除旧来源的回滚记录。

### 手动导入

**请复制完整清单。** 导入通过校验后会直接替换 `profiles/shared.toml`，不会合并条目，也不会修改 `profiles/local.toml` 或写入探针。导入沿用当前订阅源的备份和回滚规则。下次成功从 GitHub 同步时，远端清单会覆盖手动导入的版本。

1. 点击底栏「导入」或按 **P**。按 S 遇到断网、超时或限流时会自动进入同一页，显示失败原因和当前 Issue 的网页链接。
2. 用浏览器打开链接，找到「共享 Profile」下的 TOML 代码块，点击右上角的复制按钮。
3. 回到引导页，用终端的粘贴快捷键或菜单粘贴。支持整段粘贴的终端会自动导入。若显示已接收的字节数，粘贴完毕后点击「F2 导入」或按 **F2**。输入中的换行会保留。
4. 成功后用滚轮或 ↑↓ 查看变更，点击「返回」或按 Enter 返回。校验失败可重新粘贴，等待输入时点击「取消」或按 Esc 取消。

`dap sync` 遇到网络错误时输出链接和操作说明，返回退出码 2。只有 TUI 接受交互式粘贴。`--stdin` 从管道或重定向文件读到 EOF，连接交互终端时立即报错退出。可以提供 UTF-8 纯 TOML、单个 `toml` 围栏代码块，或包含唯一一个该代码块的 Issue 正文。输入最多 1 MiB，其中 TOML 清单最多 64 KiB、100 项。

在 Linux、WSL 或 macOS 中可以先预览文件，再导入。

```sh
dap sync --stdin --dry-run < profiles.toml
dap sync --stdin < profiles.toml
```

在 PowerShell 中可将剪贴板内容传入程序。第一行确保传给外部命令的中文使用 UTF-8。

```powershell
$OutputEncoding = [System.Text.UTF8Encoding]::new($false)
Get-Clipboard -Raw | dap sync --stdin --dry-run
Get-Clipboard -Raw | dap sync --stdin
```

## 自定义 profile

用 UTF-8 编辑 `~/.daplink-switch/profiles/local.toml`。每个自定义项使用一段 `[[profiles]]`，所有烧录器主机共用一份列表。例如下列两项指向同一地址，分别用于保留当前速率和显式设置 `125K`。

```toml
[[profiles]]
id = "bench"
name = "调试台"
description = "沿用烧录器主机速率"
address = "0123abcd"
rate = "keep"

[[profiles]]
id = "bench-slow"
name = "调试台低速"
description = "对端设为 125K 时使用"
address = "0123abcd"
rate = "125K"
```

| 字段 | 规则 |
| --- | --- |
| `id` | 用于 `dap set <ID>`。英文字母开头，限 1–32 位英文字母、数字、下划线和短横线。忽略大小写，允许重名 |
| `name` | 显示名，1–40 个字符，可使用中文 |
| `description` | 单行说明，可省略或留空，最多 200 个字符 |
| `address` | 8 位十六进制无线地址，按字符串填写，保留前导零 |
| `rate` | [V208 无线速率](https://oshwhub.com/ylj2000/dap_v208_v305_open)可选 `2M`、`1M`、`500K`、`125K`。`keep` 保留设备速率，仍会设置地址和 `master` 模式 |

本地和共享清单各限 100 项、64 KiB。允许重复记录，保留各文件内的顺序和数量。仅当模式为 `master` 时，地址相同且速率匹配或指定 `keep` 的所有项同时标为「当前」。例如设备的实读值为 `master`、`0123abcd` 和 `125K` 时，以上两项都匹配。改为 `2M` 后只匹配 `bench`。

`dap set bench` 需在两份清单中唯一命中。可用 `dap set local/bench` 或 `dap set shared/bench` 限定来源。若仍重名，命令列出候选项并停止，请用 TUI 逐行选择。来源和序号由程序生成，无需写入 TOML。

保存后运行 `dap list` 检查。TUI 会自动重读文件，也可以按 R 立即刷新。修改文件、刷新和连接设备均不会自动写入。TOML 解析或校验失败时，暂停应用所有 profile，仍能查询设备和撤销。修复文件后，下一次刷新会恢复列表。

## 设备识别与筛选

`dap status` 和 `dap list` 列出当前设备和全部 profile。每台烧录器主机单独显示盘符或挂载点、配置文件中的模式、地址、速率和匹配的 profile。多台设备可共用同一 profile，也可以分别应用不同的 profile。

| 参数 | 示例 | 含义 |
| --- | --- | --- |
| `--serial` 或 `-s` | `0000DEAD` | 探针上报的完整 USB 序列号，8–32 位十六进制 |
| `--busid` | `1-2` | 当前系统中的 USB 位置。Linux 和 WSL 2 使用本地 USB 路径，Windows 使用 Hub-Port，macOS 使用 8 位十六进制 locationID |
| `--vid` | `FAED` | 4 位十六进制厂商 ID |
| `--pid` | `4873` | 4 位十六进制产品 ID，支持 `4873` 和 `4874` |

条件可组合，必须同时匹配唯一设备。筛选和写入校验参数可放在子命令前或后，每个参数只能指定一次。指定条件后，匹配零台或多台都报错。未指定时，查询列出所有设备，交互界面可逐台选择，直接切换或撤销要求只有一台。即使只有一台可写，其他匹配项仍计入总数。

USB 位置以 TUI 设备行或 `dap status` 在本机显示的 Bus ID 为准，WSL 内的位置可能与 Windows 上 `usbipd list` 中的 BUSID 不同。设备可具有相同的序列号，用位置进一步区分。四项组合仍重复或位置不可用时，仅允许查看。

以下示例会写入设备。请先停止调试、烧录和串口通信，核对配置 ID 与 Bus ID 并替换示例值。Linux 和 WSL 2 的 [`set` 和 `undo` 默认按需挂载](#set-和-undo-默认按需挂载)，未挂载的设备也计入筛选结果。

```sh
dap status
dap set central --vid FAED --pid 4873 --busid 1-1
dap set tele --busid 1-2
dap undo --busid 1-1
```

## 写入与撤销

烧录器主机须具有 Horco CMSIS-DAP V208 标识和可写的 FAT 配置盘。`[base] mode` 支持 `master`、`usb`、`slave`，Linux 和 WSL 2 的 `dap mount` 也接受这三种模式。

**应用 profile 时会将模式设为 `master`**，同时按 profile 设置 `[base] addr` 和 `[advance] rate`。即使地址和速率已匹配，`usb` 或 `slave` 仍需写入模式。三项都匹配时跳过备份和写入。写入前重新核对设备、模式、地址和速率，备份原始 `CONF.TXT`。完成后关闭文件并逐字节回读，核对注释、换行、`esp_down` 等其余内容均未改变。

速率字段缺失或值未知时只允许应用 `keep`。重复的 `rate`、`[advance]` 等歧义会阻止写入。无线对端的速率需自行核对，工具只操作选中的烧录器主机。

要恢复最近一次写入前的配置，请在 TUI 按 **U**，或运行 `dap undo`。撤销仅在**同一次 USB 连接中**可用。当前模式和地址须与最近写入结果一致，撤销后恢复原模式和地址。固定速率操作还会核对和恢复速率，`keep` 操作保留当前速率。原 profile 被删除或修改后，仍可按备份撤销。重新插拔、换口或无法辨认连接时，保留原始备份供手动检查，停用对应的撤销记录。

**「已写入并校验」只确认文件写入成功。** Windows、Linux 和 macOS 可通过[配套主机固件](../firmware/README.md)自动应用写入或撤销的结果。单击配置行和按 Enter 都可能立即触发热切换或重启。

- **热切换**。主机运行参数与原文件一致、保持 `master` 和原速率、只换地址时，程序请求热切换。成功后仍可撤销。若射频重配置失败，固件可能自行重启。
- **软件重启**。其他变更需要重启才能生效。程序等待主机重新连接，核对 USB 身份、运行参数和配置文件。旧连接的预览和撤销记录失效。
- **手动插拔**。原厂固件、USB 接口不可用或自动生效未确认时，请暂停烧录。按[平台提示](#usb-与平台)卸载或弹出仍挂载的配置盘，再重新插拔主机。程序不会因回执丢失而重复写入或重发请求。

界面和 `dap status` 显示的是 `CONF.TXT` 的值。即使主机运行参数一致，烧录前也要独立核对实际连接的目标板 UID。

## 脚本与 Agent

```sh
dap status --json
```

这条命令只查询状态。写入前先检查结果中的 `State.Warning`，从 `State.Devices` 中选择 `Ready=true` 的烧录器主机并核对 `Mode`。`usb`、`slave` 也可能可写。建议将返回的四项 USB 信息作为筛选条件传给 `set` 或 `undo`。`--expect` 核对当前地址，`--expect-rate` 核对当前速率，任一不符即停止。

- `State.Profiles` 每项包含 `Id`、`Name`、`Description`、`Address`、`Rate`、`Source` 和 `Index`。`Source` 取 `local` 或 `shared`，替代旧版 `BuiltIn`。`Index` 是从 1 开始的文件内位置，只在本次读取中有效。
- `State.Devices` 每项包含 `Vid`、`Pid`、`Serial`、`BusId`、`Drive`、`Mode`、`ProfileMatches`、`Address`、`Rate`、`Ready`、`Issue`、`UndoMode`、`UndoAddress`、`UndoRate`。`ProfileMatches` 数组替代旧版 `ProfileId`，每项包含 `Source`、`Id` 和 `Index`。无匹配或模式为 `usb`、`slave` 时返回 `[]`。
- `UndoMode` 和 `UndoAddress` 给出撤销后恢复的模式和地址。两者为 `null` 时不可撤销。可撤销但 `UndoRate` 为 `null` 时保留当前速率。
- `set` 和 `undo` 的 `Changed` 只表示是否实际写入，包括只改模式。临时挂卸不计入变更。`Changed=false` 表示本次没有写入，也不会再次请求生效。`ReplugRequired=true` 时先确认卸载成功，再按提示手动插拔。`RadioVerified` 始终为 `false`，烧录前须独立核对目标。
- Linux 和 WSL 2 的 `status` 和 `list` 仅在 `State.Devices` 中列出已挂载配置盘，未挂载的设备信息见 `State.Warning`。默认的 `set` 和 `undo` 返回目标盘最后一次核验的配置，设备项另含 `MountStatus`。值为 `unmounted` 时已释放临时挂载，`Drive` 为空。`existing` 表示保留已有挂载。若 `Ready=false`，请先查看 `Issue`。
- **`MountStatus=unmount_failed` 时请勿拔线。** 此时 `Ready=false`、`Ok=false`，退出码为 `2`。若 `Changed=true`，配置已写入并校验。检查 `Drive` 和 `Message`，解除占用后只重试卸载，切勿自动重跑写命令。
- `mount` 和 `unmount` 成功时，复用已有挂载返回 `Changed=false`，新挂载、卸载或清理残留返回 `Changed=true`。若残留已清理但重新挂载失败，退出码为 `2`，`Message` 会说明已完成的清理和失败原因。
- `dap config --json` 返回主配置 `Path`、各目录及用途 `Paths`、`Subscription`、`CacheSource`、`UpdateMethod`、`SyncedAt`、`LocalCount`、`SharedCount`。`Changed` 表示是否创建或迁移了文件。
- `UpdateMethod` 区分 `github` 和 `manual`，`SyncedAt` 保存最近一次成功更新的 UTC 时间。没有更新记录时两者均为 `null`。`dap status --json` 的 `State` 也包含这两项。
- `dap sync --json` 成功时返回 `Source`、`UpdateMethod`、`Changes` 和 `DryRun`。`Changed` 表示共享清单内容或订阅源有变更且已保存，预览时恒为 `false`。遇到网络错误时返回 `IssueUrl` 和 `Hint`。配置、同步和挂载命令的 `State` 为 `null`。

| 退出码 | 含义 |
| --- | --- |
| `0` | 命令完成，无筛选查询的设备列表可能为空 |
| `2` | 参数、设备、校验或挂卸错误，详情见 `Message`。写入可能已经完成 |

## USB 与平台

| 环境 | 配置 |
| --- | --- |
| Windows | 自动应用需要探针自带的 WinUSB 接口，通常无需管理员权限 |
| WSL 2 | 安装 Linux 版，先转发 USB，再检查配置盘。设备仍归 Windows 使用时，可在 Windows 中直接运行 `dap.exe` |
| Linux | TUI、`set` 和 `undo` 默认按需挂载，读写后释放临时挂载。自动生效还需对应 USB 设备的读写权限 |
| macOS | 配置盘需挂载到 `/Volumes` 下并可读写，允许访问 USB 配件。手动插拔前先弹出仍挂载的配置盘 |

另见[硬件配置说明](https://oshwhub.com/ylj2000/dap_v208_v305_open)。

### WSL 2 转发 USB 设备

按[微软的 USB 连接指南](https://learn.microsoft.com/zh-cn/windows/wsl/connect-usb)安装 usbipd-win，保持 WSL 2 终端打开。在 Windows PowerShell 中运行 `usbipd list`，按 VID 和 PID 找到探针。以下以 BUSID `4-4` 为例，请替换为实际值。

首次共享时在管理员 PowerShell 执行 `usbipd bind --busid 4-4`。已显示为 Shared 的设备可以跳过这一步。接下来在普通 PowerShell 执行转发。

```powershell
usbipd attach --wsl --busid 4-4
usbipd list
```

在 WSL 中运行 `lsusb` 核对 `faed:4873` 或 `faed:4874`，再用 `lsblk -o NAME,FSTYPE,MOUNTPOINTS` 检查配置盘。USB 转发和文件系统挂载是两个步骤。仅能通过 Windows 盘符访问文件时，Linux 无法核对 USB 身份。

转发期间 Windows 无法同时使用该设备。重新插拔或重启 WSL 后请重新核对 BUSID 并执行 `attach`。烧录器主机软件重启后若未重新连接，也请检查转发状态。若需要将设备交回 Windows，先在 WSL 卸载配置盘，再在 PowerShell 执行 `usbipd detach --busid 4-4`。详见 [usbipd-win 的 WSL 使用说明](https://github.com/dorssel/usbipd-win/wiki/WSL-support)。

### Linux 和 WSL 2 挂载配置盘

以下命令在 Linux 终端执行。使用便携包时将 `dap` 换成 `./dap`。请以普通用户运行，避免将预设和备份写到 root 的用户目录。

#### TUI 默认按需挂载，读写完立即卸载

直接运行 `dap` 或 `dap tui`。多台时单击主机行或按 **Tab** 选择写入目标。只想使用一台可运行 `dap tui --busid 1-2`，换成实际位置。显式筛选会计入尚未挂载的盘，匹配多台或多个分区时暂停操作。

| 操作 | 配置盘访问 |
| --- | --- |
| 启动或接入 | 逐台挂载新发现且能唯一识别的 V208，读完一台立即卸载，再处理下一台 |
| 空闲、选机、预览、同步、导入 | 显示上次读取的值。约每 2 秒检查连接、挂载变化和本地清单，不反复读盘 |
| R | 逐台重读，包含上次挂载失败的设备。若某台上次卸载失败，本次只重试该台的卸载 |
| 写入或撤销 | 只访问选中的配置盘。核对原值、备份、写入并回读后尝试自动生效。操作结束即释放临时挂载，跳过写入或出错时也会尝试释放 |
| 软件重启 | 主动重启前先卸载临时盘。重连后按需挂载新盘，复核配置后立即卸载本次新建的挂载 |

已有的 `dap mount`、桌面和其他程序的挂载都只复用。TUI 会在热切换前同步配置盘，若需主动重启则保留已有挂载，提示手动插拔。`--no-auto-mount` 下也遵守此规则。热切换遇到射频故障时，固件仍可能自行复位。

其他程序修改了配置时，按 **R** 查看新值。写入前发现模式、地址或速率与预览不符，程序会停止写入并显示重读结果。重新核对后用方向键选择目标。

同次连接内可以反复应用和撤销。每次插拔或软件重启都按新连接重新读取，即使序列号和 USB 位置与之前相同，也会清空旧预览、撤销状态和插拔提醒。系统无法提供 USB 连接标识时，TUI 可用内核盘实例编号 `diskseq` 辅助判断配置快照和撤销是否有效，自动生效仍需 USB 连接标识。两者都取不到时仍能读配置，但会暂停跨挂载写入。此时可以先挂载，再按 **R** 在同一挂载上操作。

需要密码时，程序暂时离开界面，让系统 `sudo -v` 在原终端提示输入。授权后会重新核对设备。取消授权或挂载失败时仍可浏览本地清单，按 **R** 重试。同一连接的定时刷新不会反复要求输入密码。若正处于粘贴导入页，返回主界面后按 **R** 授权。

**按当前设备的卸载结果决定何时拔线。**

- **配置盘已卸载**。若需手动插拔，可直接重新插拔，无需退出 TUI。
- **由原工具卸载**。拔线前请用原工具卸载。
- **卸载失败，请勿拔线**。即使热切换成功也要先处理卸载失败。程序锁定该台，其他设备仍可使用。检查挂载点、权限和占用进程后按 **R**。程序重新核对原挂载再尝试卸载，不会重复写入、重发生效请求或强制卸载。

按 **Q**、**Esc** 或 **Ctrl+C** 退出时，只对本次 TUI 尚未卸载的盘重试，并在终端报告这些盘的结果。仍有失败项时返回退出码 2。已成功卸载的盘无需再处理。

`dap --no-auto-mount` 或 `dap tui --no-auto-mount` 关闭本次 TUI 的自动挂卸和残留清理。此时 TUI 只检测已挂载的盘，在其他终端挂载后可按 **R** 刷新。

#### set 和 undo 默认按需挂载

单台设备可以直接运行 `dap set central`。同一次 USB 连接内，运行 `dap undo` 即可撤销。两条命令均会检查所有匹配的在线配置盘，包括未挂载、只读或配置异常的盘。匹配多台或多个分区时，程序会在挂载前停止并列出候选项。多台时请用 `--busid` 等参数指定一台。

- **未挂载**。只临时挂载选中的盘，在同一次挂载内完成读取、校验和写入。配置已匹配、校验未通过或写入出错时也会尝试卸载。需要软件重启时，先卸载临时盘，重连后按需挂载复核，再释放临时挂载。
- **已有挂载**。复用并保留 `dap mount`、桌面或其他程序的挂载。可请求热切换。需要主动重启时会提示手动处理，请先用原工具卸载再拔线。
- **卸载失败**。请勿拔线。先核对挂载点、权限和占用进程，再按提示运行 `dap unmount --busid 1-2`，将示例位置换成提示中的 Bus ID。该命令只处理卸载，不会重写配置。

**升级已有脚本时请注意**，即使用 `--json` 或重定向了输入输出，默认的 `set` 和 `undo` 也可能挂载并写入此前未挂载的设备。需要保留原流程时请加 `--no-auto-mount`，例如 `dap set central --no-auto-mount` 或 `dap --no-auto-mount undo`。这个选项可放在子命令前或后，只能指定一次。

#### 手动挂卸和非交互命令

`dap status`、`dap list` 和重定向或 `--json` 触发的默认查询不会自动挂卸或请求授权。未挂载时仍能列出本地清单和挂载提示。要通过查询命令读取设备配置，请先挂载配置盘。

`set` 和 `undo` 加上 `--no-auto-mount` 后只查找已挂载的配置盘，要求目标盘可读写，跳过按需挂载和残留清理。此模式保留原有 CLI 的重启流程，**请求软件重启前仍会尝试非交互卸载**。专用挂载点使用 `sudo -n`，重连后尝试恢复挂载。桌面挂载使用 `udisksctl`，重连后等待桌面重新挂载。权限不足或盘忙时不会强制卸载或发送重启请求。若未恢复挂载，请检查 `dap status`，必要时运行 `dap mount`。需要手动插拔时，先用 `dap unmount` 卸载仍挂载的专用盘，其他盘用原工具卸载。

`mount` 和 `unmount` 使用[同一组筛选条件](#设备识别与筛选)。以下示例会写入设备，请先核对并替换 Bus ID 和配置 ID。

```sh
dap mount --busid 1-2
dap status --busid 1-2
dap set central --busid 1-2 --no-auto-mount
dap unmount --busid 1-2
```

`dap mount` 要求唯一在线的整盘或分区。专用挂载点是 `/run/daplink-switch-<UID>-<VID>-<PID>-<序列号>-<Bus ID>`。新建挂载后，程序核对 USB 身份、`README.TXT` 标识、`CONF.TXT` 和读写状态，校验通过才在本机登记。校验或登记失败时，程序会尝试卸载刚挂载的盘并报错。已正常挂载的盘可以复用，旧版挂载不会补登记，在线时仍可用 `dap unmount` 卸载专用挂载点。

#### 意外拔出后清理残留

- 同一台烧录器主机重新接回原位置后，TUI、`set`、`undo` 的默认按需挂载和 `dap mount` 都会尝试清理占用目标位置的已登记残留，再重新核对设备并挂载。退出 TUI 时也会检查本次新挂的盘是否留下残留。`dap mount --no-auto-unmount` 只对这次手动挂载跳过清理，遇到冲突就停止。
- 设备已拔走或换了 USB 口时，可以运行 `dap unmount`。它会一起筛选在线设备和当前用户的专用挂载点。匹配多项时会列出 Bus ID，可用 `dap unmount --busid 1-2` 指定原位置。若同一设备已接回原位置但尚未重新挂载，这条命令只清理旧挂载。
- 只有本次系统启动中由 `dap` v3.2.0 或更高版本登记的整卷 FAT 挂载才可清理。用户、USB 身份、挂载点、挂载 ID 和块设备号必须与登记一致，且系统中已找不到旧块设备号。缺少登记、设备号被复用或无法核对时，请按提示人工检查。只读或读配置失败不会触发清理。
- 清理只使用普通卸载。盘忙、权限不足或挂载记录变化时会停止并报告原因。清理残留无法补救拔出前尚未写完的数据，正常操作仍请先卸载再拔出。

#### 故障排查

- `lsusb` 有探针，`lsblk` 看不到配置盘时，检查 Linux 内核是否支持 USB 大容量存储，以及设备是否提供配置盘。挂载命令需要 Linux 能识别块设备。
- 普通用户挂卸配置盘时，程序通过 `sudo` 调用系统的 [mount](https://man7.org/linux/man-pages/man8/mount.8.html) 和 [umount](https://man7.org/linux/man-pages/man8/umount.8.html)。`set`、`undo`、`mount` 和 `unmount` 仅在三个标准流均为终端且未指定 `--json` 时允许提示输入密码。其他情况只使用 [sudo -n](https://man7.org/linux/man-pages/man8/sudo.8.html)，需要密码就立即报错。可先在交互终端运行 `sudo -v` 或 `dap mount`，再执行脚本。
- 如果发行版的 util-linux 缺少 `--onlyonce`、`--mkdir` 等选项，可用系统工具手动挂载 FAT 卷，确保当前用户有读写权限。再次运行 `dap status` 核对设备。

## 本地数据

- `~/.daplink-switch/config.toml` 保存订阅设置。升级时，旧版手写清单自动备份到同目录的 `config.toml.bak` 并迁入 `profiles/local.toml`。若目标或备份已存在，程序会保留文件并提示手动迁移。
- `~/.daplink-switch/profiles/local.toml` 保存本地 profile，`shared.toml` 保存共享缓存，`profiles/backups/shared.toml` 仅保留上一个可回滚版本。
- `~/.daplink-switch/backups/<VID>-<PID>-<序列号>-<Bus ID>/` 保存写入前的原始 `CONF.TXT`。文件名包含备份顺序、连接标记和操作前后的配置。
- Linux 和 WSL 2 的 `~/.daplink-switch/mounts/` 保存当前用户的专用挂载登记。成功卸载或清理残留后会移除对应登记。

Windows、各 WSL 发行版和其他系统使用各自的用户目录。卸载程序会保留这些文件。
