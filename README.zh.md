# AmazMe

**纯 Rust + GPUI 打造的原生多 Harness AI 编程代理桌面驾驶舱。**

[English](README.md) | 简体中文

AmazMe 基于纯 Rust、[GPUI Kit](https://crates.io/crates/gpui-kit) 与 Tokio 构建，将 `Pi`、`DeepSeek Harness` 以及任意 `ACP` 兼容编程代理并排编排在同一个 Metal 硬件加速的原生 macOS 桌面工作台中。**零 Electron、零 WebView、零隐藏上下文（Zero Hidden Context）、零游戏化视觉噪音。**

## 核心特性

- **极致原生桌面体验**：GPUI Kit Metal 原生渲染、macOS 无边框融合标题栏、标准原生菜单栏（`AmazMe` / `File` / `Edit` / `View`）、克制高对比度的浅/深双主题，以及中文 IME 友好的多行输入框。
- **多 Harness 一等公民并行编排**：在同一工作区或跨工作区并行运行 `Pi RPC`、`DeepSeek Harness` 与 `ACP v1` 会话，不绑定单一厂商 CLI。
- **Zero Hidden Context（零隐藏上下文 / 零隐式记忆）**：本地仅通过 `0600` 原子写入保存显式 UI 布局与工作区路径，绝不悄悄保存或注入用户画像、历史记忆或隐藏提示词；桌面上下文仅在用户手动勾选附加芯片后以 `<desktop_context>` 透明拼接。
- **OS 沙箱审计与跨会话审批中心**：在工具调用卡片上直接呈现操作系统级沙箱边界（`Seatbelt` / workspace-write / read-only / 拦截路径），并通过全局 **Approval Inbox** 统一处理全部并行会话的权限与扩展交互请求。
- **双向桌面 Bridge（`amazme-ctl`）**：全部 Harness 子进程与嵌入式 PTY 自动注入环回 Bridge 凭证（`$AMAZME_BRIDGE_URL`、`$AMAZME_BRIDGE_TOKEN`），单会话 `Pi` 子进程（以及在会话激活后重启的内置 PTY）还会注入 `$AMAZME_SESSION_ID`（多会话复用的 ACP/DSH 子进程不绑定单一会话 ID），支持脚本与 Agent 工具查询工作区上下文或一键在右侧检视器打开指定文件行号与 Git Diff。

## 支持的 Harness 协议

| Harness | 通信协议 | 核心能力 |
| --- | --- | --- |
| **Pi** | `pi --mode rpc`（stdio LF-only JSONL） | 流式正文与 Thinking、`steer` / `follow_up`、动态切换模型与思考深度、上下文统计与压缩、分支会话树与 `fork`、双向 `extension_ui_request` |
| **DeepSeek Harness (DSH)** | `dsh --profile acp`（或本地源码仓 `pnpm --dir <repo> run --silent dsh --profile acp`） | 流式事件、思考深度切换、审批决议（自动补全工具上下文）、OS 沙箱审计元数据（`SandboxAuditInfo`） |
| **ACP v1 代理**（`claude-agent-acp`、`codex-acp`、`Gemini CLI`、`OpenCode` 及自定义路径） | JSON-RPC 2.0 ACP v1 over stdio | `initialize`、`session/new`、`session/prompt`、`session/cancel`、`session/update`（含内联 Diff 与用量）及反向 `session/request_permission` |

## 架构总览

```mermaid
flowchart LR
    UI["amazme-ui\nGPUI 视图 · 四合一检视器 · PTY"] <--> APP["amazme-app\nAppRuntime · 原生菜单 · 生命周期"]
    APP <--> HARNESS["amazme-harness\nPi RPC · DSH · ACP · Git · Bridge"]
    CTL["amazme-ctl\n双向 CLI 客户端"] <-->|127.0.0.1:0 + 256-bit Bearer| HARNESS
    UI --> CORE["amazme-core\n领域模型 · Diff 引擎 · AppStateStore · 偏好"]
    HARNESS --> CORE
    APP --> CORE
```

详细 5-crate 分层、协议边界与零孤儿进程回收机制见 [docs/architecture.md](docs/architecture.md)。

### 右侧四合一检视面板（Inspector）

1. **Diff & Files**：工作区 Git 变更列表与 `Unified` / `Split` Diff 视图，支持点击文件或通过 `amazme-ctl open` 跳转到带行号高亮的文件预览。
2. **Context & Tree**：堆叠式上下文窗口水位条（System / History / Tool Outputs / Images / Remaining）、Prompt Cache 命中率、成本、一键 `Compact` 与递归 **Session Branch Tree**（每节点一键 `Fork`）。
3. **Approvals**：跨全部并行会话聚合的全局 `ApprovalInbox`，按 `approval_id` 精准回传决议至源 Harness 驱动。
4. **Terminal**：基于 `portable-pty` + `alacritty_terminal` 的原生嵌入式 PTY 终端，自动跟随当前工作区目录并适配浅/深主题 ANSI 配色。

## 双向 Bridge CLI（`amazme-ctl`）

桌面端启动时自动监听 `127.0.0.1:0`（仅限本机环回）并生成每次启动独立的 256-bit 随机 Bearer Token（常量时间校验）：

```bash
# 离线探测本机已安装的 Harness（无需启动桌面端）
./start.sh ctl discover
./start.sh ctl discover --json

# 在 AmazMe 会话或内置 PTY 终端内（或手动传入 --url / --token）：
amazme-ctl status
amazme-ctl context --json
amazme-ctl sessions --json
amazme-ctl open src/main.rs:42
amazme-ctl open crates/amazme-app/src/runtime.rs --diff
amazme-ctl prompt "运行 cargo test 并总结失败项" --mode follow-up
amazme-ctl notify "构建完成" "全部 53 项工作区测试通过" --level info
```

## 快捷键一览

| 快捷键 | 功能 |
| --- | --- |
| `⌘K` | 打开模糊搜索命令面板 |
| `⌘N` | 在当前工作区新建会话 |
| `⌘B` | 折叠 / 展开左侧边栏 |
| `⌘I` | 折叠 / 展开右侧四合一检视器 |
| `⌘J` | 打开并聚焦嵌入式 PTY 终端 |
| `⌘⇧T` | 切换浅色 / 深色主题 |
| `⌘⏎` | 批准顶部待审批请求（在 Approvals 面板聚焦时） |
| `⌘⌫` | 拒绝顶部待审批请求（在 Approvals 面板聚焦时） |
| `Esc` | 关闭浮层/输入框，或中止当前流式生成（终端聚焦时直传原始 `0x1b`） |
| `Enter` / `⇧Enter` | 发送提示词 / 换行 |
| `⌘Q` | 优雅退出 AmazMe（自动回收全部子进程与 Bridge） |

## 快速开始

### 环境要求

- Rust 工具链（`edition = 2024`，已于 macOS Apple Silicon 实测通过）
- 按需安装任意本地 Harness：`pi`、`dsh`、`claude-agent-acp`、`codex-acp`、`gemini`、`opencode`，或在 `preferences.json` 中配置 `custom_harness_paths`

### 启动与构建命令

```bash
# 构建并启动桌面端（Debug）
./start.sh

# 构建并启动桌面端（Release 优化版）
./start.sh --release

# 全量构建 Release 产物
./start.sh build --release

# 运行代码规范与严格质量门禁（fmt + clippy -D warnings + 全量测试）
./start.sh check
./start.sh test
```

### 实测 Release 二进制体积（macOS arm64）

| 产物 | 实测体积 |
| --- | --- |
| `target/release/amazme` | **31.07 MiB**（`32,577,328` bytes） |
| `target/release/amazme-ctl` | **2.24 MiB**（`2,352,112` bytes） |

## 开源协议

MIT — 详见 [LICENSE](LICENSE)。
