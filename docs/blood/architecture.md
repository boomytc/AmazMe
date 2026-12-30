# AmazMe 原生架构

AmazMe 是 Apple Silicon Mac 上的本地编程工作台。产品运行在独立的 [Blood 0.0.26 工作区](../../native/workspace.blood)中。这里记录已经落地的进程和数据边界。后续目标见[重构计划](plan.md)与[产品能力对照审计与演进蓝图](blueprint.md)，实际通过的路径见[验收记录](acceptance.md)。

## 从一次任务看进程分工

打开工程，要求助手“修复导出，核对筛选后的行数”。桌面先保存草稿和待确认请求。服务登记会话、项目身份和任务，接管模型请求、工具与后续复核。关窗时工作继续。需要批准写入或执行命令时，服务保存请求并等待。用户可以从桌面、交互终端或命令行检查同一个请求。授权只对当次操作生效。

```mermaid
flowchart LR
    D["原生工作台"] --> C["client"]
    H["console / ctl"] --> C
    C <-->|"私有 Unix socket"| S["service"]
    S <--> K["amcore / agentcore"]
    S <--> A[("conversations.sqlite")]
    S <--> B[("events.sqlite")]
    S --> M["model"]
    S --> E["executor"]
    S --> F["scan"]
    M <-->|"HTTPS 流"| P["DeepSeek"]
    E --> W["工作区 / Git / 已批准的工具"]
    F --> R["只读目录检查"]
    D -->|"用户打开"| T["独立 PTY 终端"]
```

- **实例服务**是在线时两个数据库的唯一写入者。它调度会话，在提交执行意图后启动独立进程，模型和工具返回的结果由服务核对归属后提交。审批、澄清与暂停不占用执行进程。
- **客户端**不持有数据库连接。桌面保存本地输入、待确认命令与文件编辑草稿，窗口的选区和滚动位置只在内存中。一个实例同一时间允许一个桌面写草稿，独立终端和无头客户端可以同时使用。
- **模型与工具**各有独立入口。服务只向模型进程的私有输入管道交付本次请求和凭据。工具使用单独的环境与授权路径。用户手动打开的终端拥有本机账户权限，助手不能向其注入命令。
- **离线维护**在服务退出后取得同一把实例锁，检查、备份或恢复数据库。备份和恢复目标都必须是新位置。恢复出的副本不会自动执行遗留任务。

## 源码与构建

[工作区](../../native/workspace.blood)声明 25 个包。[开发入口](../../native/run.sh)构建 9 个可执行程序。下表中的文件夹均位于 [native](../../native/)。

| 职责 | 模块 | 所有权 |
| --- | --- | --- |
| 桌面交互 | `desktop`、`icons` | BloodlineUI 主题与组件、窗口、虚拟列表、输入法、工具提示、自绘 SVG 和辅助功能 |
| 终端与命令行 | `terminal`、`console`、`ctl` | 手动 PTY、交互式助手、无头调用与钥匙串录入 |
| 生命周期和通信 | `boot`、`wire`、`client`、`service` | 确认实例、启动与连接、帧、命令和调度 |
| 本地检查 | `am`、`amcore`、`journal`、`scan` | 检查契约、状态转换、事件与只读扫描 |
| 编程任务 | `agent`、`agentcore`、`agentdb` | 会话、运行、分支、目标、证据、成员、授权、执行尝试和恢复 |
| 模型请求 | `prompt`、`vault`、`model` | 组装上下文、系统钥匙串、HTTPS、流式文本、工具参数和用量解析 |
| 工作区与外部工具 | `executor`、`projectfs`、`project`、`command`、`mcp` | 在受控进程内解析目录与版本，执行文件操作、Git、Bash 和本机 stdio MCP |
| 维护 | `maintenance` | 离线检查、一致性备份与恢复到新实例 |

产品业务逻辑使用 Blood。桌面使用[锁定的 BloodlineUI](https://github.com/boomytc/BloodlineUI/tree/a0a0a76957a969b543a4b62d9f5e464d1e0404cd/packages/kit)和 Blood 官方 UI 组件，数据库通过 `bsqlite` 操作。[依赖锁](../../native/package.lock)列出源、提交和内容标识。窗口、图形和 PTY 依赖官方包的原生绑定。图标配色、路径和持久化由桌面端 Blood 代码管理，[macOS 图标适配层](../../native/desktop/icon_host.m)只负责向 AppKit 传递 Dock 与菜单栏图像、激活窗口和读写系统色盘。[模型适配](../../native/model/curl.blood)由 Blood 直接调用系统 libcurl。钥匙串使用系统 `security` 工具。系统程序、平台库及上游原生绑定不计作自有 Blood 源码。

应用无需 Node、Electron、WebView、JS 引擎或 Blood 编译器。开发入口、签名打包脚本、Python 和 Swift 测试驱动不随应用进程运行。旧实现保留于 Git 历史，不加载原插件、旧数据库、账号、服务协议或前端路由。保留上下游 [MIT 归属](../../LICENSE)。

## 实例与数据

默认实例名为 `dev`，数据位于 `~/Library/Application Support/AmazMe/native/v1/dev/`。可用 `AMAZME_NATIVE_INSTANCE` 选择实例，或用 `AMAZME_NATIVE_HOME` 指向独立私有目录。服务检查标记、所有者、目录身份和锁。通信使用有长度上限的 Unix socket 帧、同账户检查及每次启动重新生成的本机凭据。连接正常时窗口不显示常驻状态，故障时弹出处理选项。

AmazMe 与 Pi 分开管理。没有本地 HTTP 监听端口。停止服务通过目标实例的控制通道发送请求。实例之间不共享会话、草稿、运行队列和写入保护。使用者应避免两个独立实例同时改写同一工程。

`deepseek-flash` 使用 AmazMe 专属的 macOS 钥匙串项目。同一用户下的 AmazMe 实例共用该模型凭据。实例目录、对话、工具回执、工作区快照与备份都需要妥善保管。当前设计面向受信任的本机用户，不承诺隔离同一系统账户下的任意进程。

[运行时契约](runtime.md) · [工作台](workbench.md) · [维护手册](../../native/maintenance/README.md) · [早期实验](experiments.md)
