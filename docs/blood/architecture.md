# AmazMe 原生架构

AmazMe 是 Apple Silicon Mac 上的本地编程工作台。产品运行在独立的 [Blood 0.0.30 工作区](../../native/workspace.blood)中。这里记录已经落地的进程、插件平台与数据边界。后续目标见[重构计划](plan.md)与[产品能力对照审计与演进蓝图](blueprint.md)，实际通过的路径见[验收记录](acceptance.md)。

## 从一次任务看进程分工

打开工程，要求助手“修复导出，核对筛选后的行数”。桌面先保存草稿和待确认请求。服务登记会话、项目身份和任务，接管模型请求、工具、插件钩子与后续复核。关窗时工作继续。默认情况下，需要批准写入或执行命令时，服务保存请求并等待；若已启用具备 `approve:tools` 能力的受信扩展，也可按 Pi 语义参与 `tool_call` 治理（放行、拦截或改写参数）。用户可以从桌面、交互终端或命令行检查同一个请求。

```mermaid
flowchart LR
    D["原生工作台 (desktop)"] --> C["client"]
    H["console / ctl / gateway"] --> C
    C <-->|"私有 Unix socket"| S["service（单写宿主）"]
    S <--> K["amcore / agentcore / policy"]
    S <--> REG["插件注册表 + 契约路由 (plugins / providers)"]
    S <--> A[("conversations.sqlite (v14)")]
    S <--> B[("events.sqlite")]
    S --> M["model（原生 api 适配器）"]
    S --> E["executor / runner"]
    S --> F["scan"]
    REG <--> BI["内置插件（进程内 Blood）\n供应商包 · 上下文监测 · 多智能体"]
    REG <-->|"JSON-RPC 2.0 stdio"| EXT["原生外部插件（独立进程）\nservice 端 / session 端"]
    REG <-->|"JSON-RPC 2.0 stdio（按需启动）"| PIC["amazme.pi-compat\n实例共享进程 + 每会话进程（用户 Node >= 22.19）"]
    M <-->|"HTTPS 流"| P["多供应商原生 API"]
    E --> W["工作区 / Git / 已批准的工具 / MCP"]
    F --> R["只读目录检查"]
    D -->|"用户打开"| T["独立 PTY 终端"]
```

- **实例服务**是在线时两个数据库的唯一写入者。它调度会话，在提交执行意图后启动独立进程，模型、工具和插件返回的结果由服务核对归属与能力边界后提交。审批、澄清与暂停不占用执行进程。
- **客户端**不持有数据库连接。桌面保存本地输入、待确认命令与文件编辑草稿，窗口的选区和滚动位置只在内存中。一个实例同一时间允许一个桌面写草稿，独立终端、无头客户端与可选的本地回环 Web 网关可以同时使用。
- **模型与工具**各有独立入口。服务只向模型进程的私有输入管道交付本次请求和凭据。工具使用单独的环境与授权路径。用户手动打开的终端拥有本机账户权限，助手不能向其注入命令。
- **离线维护**在服务退出后取得同一把实例锁，检查、备份或恢复数据库。备份和恢复目标都必须是新位置。恢复出的副本不会自动执行遗留任务。

## 统一插件平台与供应商底座

AmazMe 通过**一个统一注册表（`PluginRegistry`）与一套契约模型**接入内置能力、原生外部插件与 Pi CLI 1.12.0 生态：

- **三种实现形态，同一套契约**：
  1. **内置插件（进程内 Blood）**：内置供应商包、上下文监测、多智能体等在 Blood 服务进程内实现同一套清单（`amazme-plugin.json`）、能力声明、契约路由与覆盖/恢复语义。
  2. **原生外部插件（独立进程）**：不限实现语言，通过按行分隔的 **JSON-RPC 2.0 stdio 协议**（复用 `mcp` 传输实现，规范见 [native/plugins/PROTOCOL.md](../../native/plugins/PROTOCOL.md)）与宿主通信；随仓提供[参考外部插件](../../native/plugins/reference_plugin/)跑契约一致性测试，约束内置插件不拥有外部插件拿不到的隐式通道。
  3. **`amazme.pi-compat`（内置 Pi 1.12.0 兼容宿主）**：源码位于 [native/picompat/](../../native/picompat/)，随应用打包至 `AmazMe.app/Contents/Resources/picompat/`。它在架构上也是原生 JSON-RPC 2.0 协议的标准使用方，不在宿主内核开特权通道；运行时调用**用户本机已安装的 Node（`>= 22.19`，可在设置中指定路径）**，且**仅在启用了 Pi 扩展或非原生 Pi-AI 供应商时按需启动**。
- **双端生命周期（无独立 view 进程）**：
  - **`service` 端**：每个实例一个共享进程，负责动态供应商登记、目录刷新、OAuth 流程、后台任务与持久化数据。
  - **`session` 端**：每个活跃会话按需启动一个独立进程、空闲自动回收，负责事件钩子、自定义/覆盖工具、命令、快捷键与会话级状态。
- **`data_owner` 数据隔离与迁移**：存储命名空间与安装 ID 解耦（`data_owner` 默认等于插件 ID），持久化在 `conversations.sqlite` v14 的独立键值表、结构表与会话自定义条目/标签表中，支持插件改名与数据迁移而不丢弃用户数据。
- **声明式 BloodlineUI 视图与原生 ANSI 面板**：插件不直接绘制像素，也不运行 WebView/DOM。插件向 14 个细粒度 UI 插槽（`composer.*`、`titlebar.item`、`rail.section`、`session.*`、`message.foot`、`tool.card`、`settings.*`、`popover.model`、`panel.right_tab`）推送由 10 种 BloodlineUI 原语构成的声明式视图树，并可只读订阅 7 类宿主状态（`model.selection`、`composer.draft`、`session.active`、`run.status`、`usage.context`、`usage.balance`、`theme`）。宿主负责排版、主题、焦点与辅助功能；原生等宽 `ansi_panel` 渲染 ANSI SGR 网格并将按键与尺寸变化回传插件（同时承载 `pi-tui` 组件与自定义渲染器）。
- **Pi-AI 1.12.0 生成的内置供应商底座**：开发期脚本 [generate_pi_catalog.mjs](../../native/providers/generate_pi_catalog.mjs) 读取固定版本 `@earendil-works/pi-ai` 1.12.0 目录，产出内置供应商包（[builtin_models.json](../../native/providers/builtin_models.json)、[generated_catalog.blood](../../native/providers/generated_catalog.blood)）与模型进程域名白名单（[generated_allowlist.blood](../../native/model/generated_allowlist.blood)）提交入库，**核心应用运行时无需 Node**。供应商注册表按「内置包 < 共享进程登记的扩展供应商 < 用户 `models.json` < 设置覆盖（`ModelPrefs`）」四层合并；原生 `model` 进程按 `api` 类型与 `compat` 字段分派（原生支持 `openai-completions`、`openai-responses`、`anthropic-messages`、`google-generative-ai`），其余 Pi-AI 协议交由 `amazme.pi-compat` 共享进程处理。

## 源码与构建

[工作区](../../native/workspace.blood)声明 30 个 Blood 包。[开发入口](../../native/run.sh)构建 11 个 Blood 可执行程序与 2 个 macOS Swift 原生系统桥（`amazme-voice`、`amazme-ax`），打包脚本 [bundle.sh](../../native/mac/bundle.sh) 将 13 个 arm64 Mach-O 二进制与 `Contents/Resources/picompat/` 组装为 `AmazMe.app`。下表中的文件夹均位于 [native](../../native/)。

| 职责 | 模块 | 所有权 |
| --- | --- | --- |
| 桌面交互 | `desktop`、`icons` | BloodlineUI 主题与组件、窗口、虚拟列表、声明式插件视图与 ANSI 面板、输入法、工具提示、自绘 SVG 和辅助功能 |
| 终端与命令行 | `terminal`、`console`、`ctl`、`gateway` | 手动 PTY、交互式助手、无头调用、钥匙串录入与默认关闭的本地回环 Web 漫游网关 |
| 生命周期和通信 | `boot`、`wire`、`client`、`service` | 确认实例、启动与连接、帧、命令和调度 |
| 本地检查 | `am`、`amcore`、`journal`、`scan` | 检查契约、状态转换、事件与只读扫描 |
| 编程任务与策略 | `agent`、`policy`、`agentcore`、`agentdb` | 会话、运行、分支、目标、Swarm、Rewind、四级权限策略、授权、执行尝试与 v14 持久化恢复 |
| 供应商与模型请求 | `providers`、`prompt`、`vault`、`model` | Pi-AI 1.12.0 内置目录、四层供应商注册表、上下文组装、系统钥匙串（含别名与 OAuth）、HTTPS 与原生协议流式解析 |
| 统一插件与兼容层 | `plugins`、`picompat` | JSON-RPC 2.0 stdio 进程监管、清单与能力校验、带版本契约路由、声明式视图 AST、独立包管理与 Pi 1.12.0 兼容宿主 |
| 工作区与外部工具 | `executor`、`runner`、`projectfs`、`project`、`command`、`mcp` | 受控进程内解析目录与版本，执行文件操作、Git、受限 Bash、受控后台终端和 stdio / HTTP MCP |
| 维护 | `maintenance` | 离线检查、一致性备份与恢复到新实例 |

产品业务逻辑使用 Blood。桌面使用[锁定的 BloodlineUI](https://github.com/boomytc/BloodlineUI/tree/a0a0a76957a969b543a4b62d9f5e464d1e0404cd/packages/kit)和 Blood 官方 UI 组件，数据库通过 `bsqlite` 操作。[依赖锁](../../native/package.lock)列出源、提交和内容标识。窗口、图形和 PTY 依赖官方包的原生绑定。图标配色、路径和持久化由桌面端 Blood 代码管理，[macOS 图标适配层](../../native/desktop/icon_host.m)只负责向 AppKit 传递 Dock 与菜单栏图像、激活窗口和读写系统色盘。[模型适配](../../native/model/curl.blood)由 Blood 直接调用系统 libcurl。钥匙串使用系统 `security` 工具。系统程序、平台库及上游原生绑定不计作自有 Blood 源码。

**核心 AmazMe 应用仍无需 Node、Electron、WebView、内嵌 JS 引擎或 Blood 编译器**；打包出的 13 个 Mach-O 二进制均仅链接 macOS 系统库。仅当用户主动启用 Pi CLI 1.12.0 扩展或非原生 Pi-AI 供应商时，服务才通过用户本机 Node（`>= 22.19`）按需拉起外部 `amazme.pi-compat` 进程。开发入口、签名打包脚本、Python 和 Swift 测试驱动不随应用进程运行。旧版 AmazMe 实现保留于 Git 历史，不加载旧 Electron/Pi Roam 插件、旧数据库、账号、服务协议或前端路由。保留上下游 [MIT 归属](../../LICENSE)。

## 实例与数据

默认实例名为 `dev`，数据位于 `~/Library/Application Support/AmazMe/native/v1/dev/`。可用 `AMAZME_NATIVE_INSTANCE` 选择实例，或用 `AMAZME_NATIVE_HOME` 指向独立私有目录。服务检查标记、所有者、目录身份和锁。通信使用有长度上限的 Unix socket 帧、同账户检查及每次启动重新生成的本机凭据。连接正常时窗口不显示常驻状态，故障时弹出处理选项。

AmazMe 与 Pi 分开管理。核心服务没有本地 HTTP 监听端口（可选 Web 网关默认关闭且仅绑定 `127.0.0.1`）。Pi 包安装在 AmazMe 自己的 `<instance>/pi-packages/` 目录下，不改动 Pi 的安装、进程、端口、存储或凭据。停止服务通过目标实例的控制通道发送请求。实例之间不共享会话、草稿、运行队列和写入保护。使用者应避免两个独立实例同时改写同一工程。

供应商 API Key 与 OAuth 凭据统一存储在 AmazMe 专属的 macOS 钥匙串项目中，按规范供应商 ID 隔离（兼容旧版别名读取）。`deepseek-flash` 继续作为当前真实验收基线。同一用户下的 AmazMe 实例共用模型凭据。实例目录、对话、工具回执、插件数据、工作区快照与备份都需要妥善保管。当前设计面向受信任的本机用户，不承诺隔离同一系统账户下的任意进程。

[运行时契约](runtime.md) · [工作台](workbench.md) · [插件协议规范](../../native/plugins/PROTOCOL.md) · [维护手册](../../native/maintenance/README.md) · [早期实验](experiments.md)
