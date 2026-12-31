# Profile 共享与同步设计

使用方法见[命令与平台参考](reference.md)。本文记录同步行为、迁移规则和验收场景。

维护者在一篇公开的 GitHub Issue 中编辑团队清单。队员运行 `dap sync` 或在 TUI 按 `S`，将清单保存到本机。平时浏览、切换和撤销都能离线完成。**同步只更新可选的 profile。** 要写入探针，请执行 `dap set`，或在 TUI 单击配置行，或预览后按 Enter。

## 维护和订阅

默认订阅 [trident-rm/DAPLink-Switch#1](https://github.com/trident-rm/DAPLink-Switch/issues/1)。个人可在 `config.toml` 中覆盖仓库和编号。下面的仓库和编号仅为示例。

```toml
[sync]
repo = "example-team/daplink-profiles"
issue = 42
```

维护者保存正文即发布。应由可信的维护者创建 Issue，并确认[能编辑正文的成员](https://docs.github.com/en/issues/tracking-your-work-with-issues/using-issues/editing-an-issue)都有权发布。正文只放可以公开的 profile 和说明，设备原始配置、备份和个人路径留在本地。

### Issue 正文模板

````markdown
## 共享 Profile

运行 `dap sync` 或在 TUI 按 `S` 获取最新配置。也可复制下方完整代码块，在 TUI 按 `P` 后粘贴。

```toml
[[profiles]]
id = "bench"
name = "调试台"
address = "0123abcd"
rate = "2M"
```
````

客户端通过 [GitHub 单条 Issue 接口](https://docs.github.com/en/rest/issues/issues#get-an-issue)匿名获取公开正文，无需登录、Token、Git 或 GitHub CLI。只提取 `body` 中唯一的 `toml` 围栏代码块，忽略其余说明和评论。若编号指向 PR，或正文缺少目标代码块、包含多个 TOML 块、清单为空或字段无效，报错并保留上次有效版本。

## 本地目录与 `dap config`

`dap config` 无需连接探针，一次列出各路径、用途、订阅源、更新方式、更新时间和两份清单的条目数。命令使用本机完整路径，以下示例用 `~` 代表当前用户目录。

```text
~/.daplink-switch/                当前用户的数据目录
├── config.toml                   程序设置和 GitHub 订阅源
├── profiles/                     可供所有探针使用的 profile
│   ├── local.toml                手动编辑的本地清单
│   ├── shared.toml               共享缓存，下一次同步可能覆盖手动修改
│   └── backups/                  共享配置回滚目录
│       └── shared.toml           上一版有效共享配置
└── backups/                      各探针的原始 CONF.TXT 及撤销记录

订阅源       example-team/daplink-profiles#42（自定义）
缓存订阅     example-team/daplink-profiles#42
更新方式     手动导入
更新时间     2026-12-30T14:32:00Z
本地 2 项    共享 1 项
```

- 首次执行 `dap config` 时，为缺失的主配置和本地清单创建带注释的模板。共享缓存只在首次成功同步或导入时生成。未同步时显示「尚未同步」。
- 正式运行移除 `trident`、`central`、`tele` 等内置项。未同步时仍可使用本地清单。空列表是正常状态，提示按 `S`、运行 `dap sync` 或编辑 `profiles/local.toml`。仍可查询设备和执行可用的撤销。
- 升级时先识别旧版 `config.toml` 中的 `[[profiles]]`，再创建模板。先备份原文件，将手写项按原顺序迁入 `profiles/local.toml`，成功后再更新主配置。目标已存在时保留两份原文件并提示手动处理。迁移不得覆盖已有配置或改动设备备份。
- 自动化测试在独立临时目录使用测试用的 profile，保持离线，不读取或迁移真实配置。

## 同步与回滚

| 操作 | 行为 |
| --- | --- |
| `dap sync` 或 TUI 的 `S` | 获取、校验、展示变更摘要并直接更新共享缓存。TUI 在后台执行，完成后刷新列表 |
| `dap sync --stdin` 或 TUI 的 `P` | 离线导入完整共享清单，与联网同步共用校验、差异计算、备份和替换逻辑 |
| `dap sync --stdin --dry-run` | 离线预览标准输入的变更，保留当前缓存和备份 |
| `dap sync --dry-run` | 获取并校验，显示同样的差异，缓存、备份和同步时间保持不变 |
| `dap sync --rollback` | 离线恢复上一版有效共享清单。没有可用备份时说明原因并保持原状 |
| TUI 的 `R`、定时刷新、`dap list`、`dap status`、`dap set` | 仅使用本机数据，不触发网络请求 |
| `dap undo` 或 TUI 的 `U` | 撤销烧录器主机在本次 USB 连接中的最近一次写入，恢复原模式，与共享清单回滚相互独立 |

TUI 显示最近一次更新的方式、时间和每条记录的来源。同步进行时仍可浏览已有清单。连接失败、超时、限流或 GitHub 服务暂不可用时，TUI 进入[手动导入页](reference.md#手动导入)，提供本次请求对应的 Issue 链接。配置、正文格式及本地文件错误直接报错。命令行始终非交互，只有显式指定 `--stdin` 才读取重定向输入。

粘贴页独占输入。终端提供完整粘贴事件时自动校验并导入，只提供逐键输入时用 F2 结束。更新前再次核对订阅源，避免在复制期间切换订阅导致错误覆盖。手动导入不向 GitHub 请求或验证内容，使用当前订阅管理备份。缓存头 `# dap-import` 表示手动导入，兼容原有的 `# dap-sync` GitHub 同步记录。回滚同时恢复原来的更新方式和时间。

只保留一份生效的共享清单和至多一个回滚版本。首次同步无需备份。同源清单有变化时，先备份上一版，再原子替换整个文件。远端移除的条目随之消失。内容未变时保留已有回滚版本。

更换仓库或 Issue 编号后，直到新源同步成功前仍使用旧缓存。期间 `dap config` 区分已配置的订阅源和缓存的实际来源。新源成功生效时清除旧源的回滚记录，即使两份清单内容相同也不能跨源回滚。同步和回滚都不修改 `profiles/local.toml`。

## 重复记录、状态匹配与写入选择

两个文件共用 UTF-8 TOML 格式，沿用[现有字段的格式约束](reference.md#自定义-profile)。文件决定命名空间 `local` 或 `shared`。同一文件内和跨文件均允许 ID、名称、地址、速率以及整条记录重复。保留文件内的顺序和重复次数，计算同步差异时也要能识别只删掉一条副本的变化。

假设团队使用上面的 Issue 模板，个人在 `profiles/local.toml` 中另有两条记录。

```toml
[[profiles]]
id = "bench"
name = "调试台"
address = "0123abcd"
rate = "2M"

[[profiles]]
id = "bench"
name = "调试台（保留速率）"
address = "0123abcd"
rate = "keep"
```

### 查看状态

对每台烧录器主机逐条判断。只有 `master` 模式下才会匹配 profile。先筛选地址相同的记录，再将其中速率与设备相同或设为 `keep` 的条目**全部标为「当前」**。来源、文件顺序、固定速率和 `keep` 都没有优先级。

当选中设备的实读值为 `master 0123abcd 2M` 时，三行均显示「当前」。光标 `›` 仅指向正在浏览的那一行。

```text
Profile  3 / 3          来源              地址          速率

  调试台                共享              0123abcd      2M          当前

  调试台                本地              0123abcd      2M          当前

› 调试台（保留速率）    本地              0123abcd      keep        当前
```

若实读速率变为 `500K`，只有第三行匹配。若地址改变或模式变为 `usb`、`slave`，则这三行都不匹配。应用任一项都会将模式设为 `master`。

### 选择写入目标

`dap set` 按 ID 忽略大小写查找，可用 `local/` 或 `shared/` 限定来源。只有恰好命中一条记录时才可继续写入流程。设备当前匹配哪些条目，不参与消除 ID 歧义。

| 命令 | 在上述示例中的结果 |
| --- | --- |
| `dap list` | 列出三条记录、各自来源和当前匹配状态 |
| `dap set bench` | 命中三条，列出候选并停止 |
| `dap set shared/bench` | 唯一命中共享记录，继续原有设备选择和写入校验 |
| `dap set local/bench` | 命中两条本地记录，列出候选并提示使用 TUI 逐行选择 |

选定主机后，单击配置行会直接写入该行。也可用滚轮或方向键预览，再按 Enter 或点击「应用」。悬停只提示可点击。刷新或同步改变、删除正在预览的条目时取消预览。写入前重新核对设备、来源、文件内位置和条目内容，防止同名记录顶替用户选中的目标。继续遵守[设备写入与撤销规则](reference.md#写入与撤销)。

## 脚本与 JSON

非交互命令支持 `--json`，成功和失败均输出纯 JSON。`dap config` 的文本输出由单一路径改为完整说明，读取配置路径的脚本应使用 `dap config --json` 中的 `Path`。

两项不兼容的接口变更需要同步更新调用方。

| v3.0.1 | v3.1.0 |
| --- | --- |
| `State.Profiles[].BuiltIn` | 删除该字段，改用 `Source`，正式环境取 `local` 或 `shared` |
| `State.Devices[].ProfileId` | 删除该字段，改用 `ProfileMatches` 数组。无匹配时返回 `[]` |

下例节选自上述设备的 `State.Devices` 元素。`Index` 从 1 开始，表示条目在各自来源文件中的位置。`Source` 和 `Index` 在本次读取中可以区分完全相同的记录。文件改动后位置可能改变，脚本不能将序号当作持久标识或 `dap set` 的选择参数。

```json
{
  "Mode": "master",
  "Address": "0123abcd",
  "Rate": "2M",
  "ProfileMatches": [
    { "Source": "shared", "Id": "bench", "Index": 1 },
    { "Source": "local", "Id": "bench", "Index": 1 },
    { "Source": "local", "Id": "bench", "Index": 2 }
  ]
}
```

## 验收场景

自动化测试使用临时用户目录、模拟设备和预置的 GitHub 响应。

| 场景 | 预期结果 |
| --- | --- |
| 全新安装、无网络、无探针 | `dap config` 给出说明和模板。TUI 提供首次同步引导，本地项可独立使用 |
| 旧版升级、重复启动、迁移目标已存在 | 备份先于迁移，正常迁移只执行一次。已有目标不被覆盖 |
| 模拟 Issue 的评论包含其他 TOML，正文只有一个有效块 | 只导入正文清单。再次同步相同内容时保留上一版备份 |
| GitHub 暂不可用，订阅自定义 Issue | TUI 自动显示对应链接，命令行输出引导并退出。内容错误不触发网络引导 |
| 粘贴含快捷键字母和多行文本的清单 | 不触发主界面操作，校验失败可重贴，成功后可查看变更并返回 |
| `--stdin` 输入纯 TOML、围栏代码块或完整正文 | 离线导入，预览无副作用，回滚恢复上一版清单和更新记录 |
| 预览变更、删除一条重复记录、正式同步、离线回滚 | 预览无副作用，正式同步少一条，回滚恢复原顺序和数量 |
| 返回空清单、无效字段、多个代码块或网络错误 | 旧清单仍可使用，手写项和设备备份不变 |
| 换源失败后重试成功 | 失败时旧清单可用，成功后无法回滚到上一来源 |
| 同名、完全重复、固定速率与 `keep` 同时命中 | TUI 和 JSON 各保留全部匹配项。CLI 有歧义时不写入，TUI 可逐行选择 |
| 预览后同步改变选中记录 | 旧预览失效，按 Enter 不会应用同名替代项 |
| 启动、定时刷新、按 `R`、查询及切换 | 无网络请求 |
