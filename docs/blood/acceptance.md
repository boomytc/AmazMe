# AmazMe 当前能力与验收边界

本地构建面向 Apple Silicon Mac。使用 [Blood 0.0.30 工作区](../../native/workspace.blood)和[锁定的 BloodlineUI](../../native/package.lock)。[设计文档](architecture.md)和[计划](plan.md)保留演进目标。下面按使用结果说明哪些能力可以直接验证。

## 2027 年 1 月 1 日工具链迭代（Blood 0.0.30）

26 项第一方依赖锁定到 Blood 0.0.30 发布提交 `c28f09053cb2fdabfd3bd6ee6aa8222ad3614309`。BloodlineUI 继续使用公开提交 `a0a0a769` 的 `packages/kit`。四条根授权均限定为 `.Blood` 来源，只有桌面与终端对该组件库转发 UI FFI。命令、桌面和模型包通过 `Ffi.links` 声明 macOS 链接项，模型仍用系统 libcurl。

- **存储**。新版 bsqlite 要求包声明 `.Random`，授权沿使用它的依赖传递。两个数据库仍在打开时设置并读回 WAL、FULL 同步、外键和 fullfsync。运行 `/usr/bin/python3 -B native/qa/durable_load.py` 可在独立工作区验证 1,000 轮合成写入、8 路流式任务中断、两次恢复、完整性和外键。
- **进程身份**。普通请求和订阅共用 UID 与 PID 校验。内核未返回有效 PID 或 PID 与端点记录不符时，客户端在发送凭据前关闭连接。`profile_test.py` 使用同一用户的真实套接字核对错误 PID 收到零字节，并检查六路冷启动、强杀恢复和实例隔离。
- **交互和插件**。滚动容器的 Hug 高度包含上下各 1 pt 边框。模型弹层在 600、1080 和 1320 pt 窗宽下均为 368 × 112 pt，测试覆盖触发器对齐、滑块边界、取消和松手提交。插件依赖遍历在每个根节点重置栈和访问集合，环路提前退出后不会影响无关插件。
- **离线验收**。`./start.sh check --offline` 核验 27 项锁定依赖并执行检查与 lint。插件独立验收缺少二进制时，从项目缓存读取锁定依赖，在临时目录构建。传输验收只使用合成凭据与回环 TLS，不验证真实模型账号或余额。M0 历史复验保留 0.0.25。

## 2026 年 12 月 30 日阶段记录（全量接实与真机深度打磨收口）

在 M0–M15 基线（`43fe7453`）之上完成 5 次原子落地：`ef5b208a`（核心 `service` `BgWait` 非阻塞异步 `runner` 等待状态机 + `zdr_required` 端到端持久化与自定义端点/覆盖接入）、`e1d02cc8`（设置页 4 分页签、多供应商钥匙串写入、原生图片选择/纯 Blood 尺寸解析与交互灯箱、空框输入预测与原生可视化声明式视图）、`0c70dd24`（窄原生 macOS 系统桥 `amazme-voice`：16 kHz PCM + Qwen3-ASR 优先 / `Speech.framework` 端侧离线双引擎 + 桌面麦克风/⌥⇧V/点阵音浪条与冲突恢复）、`dafcb869`（窄原生 macOS 系统桥 `amazme-ax`：分页 AX 树 + 端侧 Apple Vision OCR + 焦点/鼠标守卫 + `cua-driver` 适配与核心 `service` `computer_use` 策略/人工接管门禁）、`c2b5a8b3`（桌面端纯 Blood ISO QR v2-L 配对二维码矩阵 + 手机单手优先轻量 Web 漫游端升级）。当前产物包含 **29 个 Blood 原生包、13 个 arm64 Mach-O 原生可执行程序**（`AmazMe` + 12 个仅链系统库的辅助二进制）。

| 检查 | 结果 |
| --- | --- |
| 工具链、静态检查与单测 | Blood 0.0.26，27 项锁定依赖离线核验通过，`./start.sh check --offline` 通过，**lint 0 问题**。工作区 **471 / 471** Blood 测试与 **8 / 8** MCP 测试全部通过，0 失败、0 跳过 |
| 离线多进程与回环 TLS 全套 | `service_test`、`profile_test`、`browse_test`、`timeline_test`、`resources_test`、`author_test`、`revise_test`、`policy_goal_test`、`rewind_test`、`runner_test`、`swarm_test`、`m13_automation_test`、`gateway_test`（含升级后移动端漫游地标核验）、`m15_e2e_test`、`fault_recovery_test`、`transport_test`、`providers_test`、`local_model_test`（含非阻塞异步 `bg_start` 与四协议工具闭环）、`maintenance/verify.py`、`console/verify.py` 全部通过 |
| 新增原生系统桥实测 | `voice_bridge_test.py` 通过（`amazme-voice` 仅链系统库、屏蔽 `PI_ROAM_*`、实测 `apple_speech_offline: true`、`AMAZME_VOICE_BIN`/`MODEL` 优先路由 WAV 识别）；`ax_bridge_test.py` 通过（`amazme-ax` 仅链系统库、端侧 Apple Vision OCR 准确识别合成 PNG 文本 `"AMAZME VISION 2026"`、`dry_run` 零点击及核心 `service` `confirm_each` / `no_images_directive` / `task_auth` / `human_takeover` 门禁） |
| 离屏绘制（13 二进制版本） | `render_load.py`（1120 × 760 @1x，1,680 行 + 120 KiB 预览）：中文、英文、停止反馈 P95 分别为 **4.901、4.258、4.673 毫秒**，峰值 146 个节点 |
| 本地数据库（v13 schema） | `durable_load.py`：最近 32 条消息查询 P95 为 **0.110 毫秒**，停止确认 P95 为 **5.323 毫秒**。八路 120 KiB 预览中断后两次恢复完整，一致性和外键校验通过 |
| 本机打包、严格签名与校验 | `./start.sh build --offline` 产出 13 个 arm64 Mach-O 二进制、`AmazMe.app`（`26.1230.1`）与 `AmazMe-macOS-arm64.zip`；12 个非 UI 辅助程序均通过零 AppKit/WebKit/SwiftUI/Node 检查，全部 13 个二进制仅链 `/System/Library/` 与 `/usr/lib/`，`codesign --verify --strict --deep` 与 `shasum -a 256 -c` 均通过 |

**本轮明确未覆盖的路径**：
- 本轮最新提交 `c2b5a8b3` 上的全套前台实窗验收（`desktop_test.py` 后半段、`mention_test.py --window`、`terminal_test.py`、`file_window_test.py`、`offline.py`）与 `bundle_test.py`：因执行期间 macOS 前台焦点被外部窗口占用，`window.swift` 焦点保护安全中止（`target is not frontmost`），待桌面可独占前台时补跑一次即可完成实窗闭环（前半段拼音 IME 与关窗续跑已通过，上一基线 `43fe7453` 已完整通过 `--window` 与 `bundle_test.py`）。
- 真实付费云端模型 API、Apple Developer ID 正式签名公证、全新物理 Apple Silicon Mac 安装及真实手机经 Tailscale Serve 浏览器漫游。

## 2026 年 12 月 29 日阶段记录（M0–M15 全路线图落地与端到端闭环收口）

在 M7 基线之上连续完成 M8–M15 全部里程碑，经 `de5558dc` / `e2c5d26e` / `37d4c95f` 端到端闭环，再经复核加固提交 `dc288b6c`（真实 Git 工作区回退恢复、Anthropic/Gemini 并行工具结果合并、OpenAI Responses `output_item.added` 关联、独立 Worktree Swarm 调度与 Cron 位掩码加速）、`35c97b2a`（核心 `service` `readonly`/`approve`/`approve_and_send` 权限矩阵与异步指令审计）及 `a5d5374f`（桌面端真实本地 `gateway` 子进程与 `/admin/*` 控制桥、跨会话控件状态隔离、弹窗 Esc 保护与主题工作室实时生效）完成收口（29 个 Blood 原生包、11 个 arm64 Mach-O 可执行程序、`conversations.sqlite` schema v13、4 个新增核心包 `providers` / `policy` / `runner` / `gateway`）。下列结果来自本机一次性无中断实测复验，计时仅用于回归对比，不代表跨硬件统一承诺。

| 检查 | 结果 |
| --- | --- |
| 工具链和静态检查 | Blood 0.0.26，27 项锁定依赖离线核验通过，`./start.sh check --offline` 通过，**lint 0 问题**。工作区 **470 项** Blood 测试全部通过（另含 MCP **8 项**独立测试），0 失败、0 跳过 |
| M8 多协议工具调用与余额回环 TLS | `providers_test.py`、`transport_test.py` 与 `local_model_test.py` 通过：DeepSeek / OpenAI Responses（含 `output_item.added` 关联）+Fast+ZDR / Anthropic Messages（含连续 `tool_result` 合并与缓存） / Google Gemini（含连续 `functionResponse` 合并）四协议均在回环 TLS 上完成真实 `service -> model -> tool -> model` 工具调用闭环，只读余额 API（禁重定向/429 退避/禁任意主机/零凭据泄露）及 180+ 模型目录单测通过 |
| M9 权限策略与 Goal 深化 | `policy_goal_test.py`、`local_model_test.py` 与 `policy` 单测通过：4 级权限矩阵、子任务单调收窄拒绝提权、高危命令/越界/符号链接/预算/过期/撤销、持久化审计、SIGKILL 恢复、Goal 证据校验与 3 次打回暂停、快捷答复（保留草稿、审批绝不静默通过）与文件选择互斥 |
| M10 检查点 Rewind 与会话引用 | `rewind_test.py`、`local_model_test.py` 与 `command` 单测通过：`service` 在可写轮次自动抓取零污染 Git 临时索引检查点（`refs/amazme-rewind/`，兼容不可读文件且保留用户暂存修改）并自动沉淀按轮文件差异；真实 `op="rewind"` 经临时索引恢复工作区修改/删除新增文件且保持 `.git/index` 零污染并留存备份树，单轮撤销/2 分钟预览/300 文件/外部冲突/硬链接/ACL 校验、跨会话按需检索权限边界、受控临时目录废纸篓指纹校验通过 |
| M11 受控持久后台终端 | `runner_test.py` 与 `local_model_test.py` 通过：`service` 常驻托管 `runner` 并在 Agent 工具调用闭环中真实执行 `bg_start`/`bg_read`/`bg_write`/`bg_stop`（受 M9 策略、跨会话 `job_id` 防劫持、按会话归属与匹配超时期限约束，停服整组回收零孤儿），另有 220 KiB 输出洪水有界环形缓冲背压、越界/只读策略拒绝与服务重启持久记录 |
| M12 动态 Swarm 与多文件整合 | `swarm_test.py`、`local_model_test.py` 与 `agentcore` 单测通过：`service` 调度循环自动派发异构 Swarm 成员子会话（绑定真实独立 Git worktree 目录并按 worktree 收窄 `allowed_roots`，受并发/预算/单调收窄约束）并自动触发强制只读 Reviewer 复核与打回返工（3 次上限自动暂停 + 下游失效传播 + 精确子会话归属取消 + 失败态收敛）、20 条游标分页消息板、迟到旧版本拒绝、多文件冲突检测与父取消级联 |
| M13 调度/编排/MCP/视图/语音/自动化 | `m13_automation_test.py`、`local_model_test.py` 与单测通过：`service` 主循环自动按 UTC 5 字段位掩码 Cron 与一次性计划定时唤醒派发（无计划零轮询，跨会话定时 ID 防劫持，错过策略 `skip`/`catch_up_once` 与持久化防重）、无 JS 有界批量工具编排审批暂停恢复、回环 Streamable HTTP/SSE MCP、BloodlineUI 声明式视图与可实时切换配色的三轴主题工作室、纯 Blood 中文 ITN 护栏、Mac AX 600ms 焦点守卫/截断树拒点/禁图 OCR/一键接管/4 阶段中断归因 |
| M14 独立 Blood Web 漫游网关 | `gateway_test.py` 与 `desktop_test.py` 通过：编译产物 `gateway` 默认关闭且拒绝非 `127.0.0.1` 绑定、120 秒一次性配对防重放、只读/可审批分级授权、CSRF/Origin（`*.ts.net`）拦阻、非阻塞 `watch` 连接核心 `service`（Mac/CLI 变更实时唤醒空闲 Web SSE 且服务重启后自动重连）、`wire.Envelope` 传播 `web:<device_id>` 与 `readonly`/`approve`/`approve_and_send` 范围由核心 `service` 直接拦截越权与提权（含 `set_policy`/`schedule_save`/`bg_write`）并记录按设备审计、即时吊销断连、停机零监听端口 |
| M15 三方综合与全生命周期 | `m15_e2e_test.py` 4/4 场景全部通过（Pi 综合、Pi Durable 综合、Pi Roam+插件综合、安装/备份/回退/卸载零触碰用户项目与 Pi） |
| 桌面交互控件与前台实窗验收 | `./start.sh test --offline --window` 一次性无中断退出码 0 通过（用时 **7 分 14 秒**），覆盖 `controls_m8_m14_tests.blood` 离屏 `ui.Scene` 交互/RPC/跨会话隔离单测及 `desktop_test.py` 前台实窗真实点击（底部栏模型·强度弹窗切模型、上下文/余额环、双 Esc 回退时间线、自治策略切换/撤销、以及设置页真实启动 `gateway` 子进程 -> 签发配对码 -> HTTP `/api/pair` 换取凭据 -> 刷新设备 -> 即时吊销 401 -> 关闭网关零监听端口），同时保持中文输入法、草稿写盘保护、弹窗层级、关窗续跑、独立终端、暂停强杀跨端恢复、队列撤回、归档引用与备份恢复全绿 |
| 离屏绘制（v13 工作台） | `render_load.py`（1120 × 760 @1x，1,680 行 + 120 KiB 预览）：中文、英文、停止反馈 P95 分别为 **2.930、2.992、2.792 毫秒**，峰值 146 个节点 |
| 本地数据库（v13 schema） | `durable_load.py`：最近 32 条消息查询 P95 为 **0.070 毫秒**，停止确认 P95 为 **5.107 毫秒**。八路 120 KiB 预览中断后两次恢复完整，一致性和外键校验通过 |
| 本机打包、签名与独立解包实测 | `./start.sh build --offline` 产出 11 个 arm64 二进制、`AmazMe.app`（`26.1230.1`）与 `AmazMe-macOS-arm64.zip`。`codesign --verify --strict --deep`、`shasum -a 256 -c` 与 `bundle_test.py` 全部通过（仅依赖系统库，受限 PATH 启动、两次关窗重连服务 PID 不变、离线恢复通过） |

**明确未覆盖的外部环境边界**：
- 真实付费模型 `deepseek-flash` 及其他厂商云端 API 实调（本轮无费用授权，严格保持零收费外联）。
- Apple Developer ID 正式签名与 `notarytool` 公证（本机无发行证书，打包脚本已支持 `AMAZME_CODESIGN_ID` 与 `AMAZME_NOTARY_PROFILE`，本轮以 ad-hoc 签名验收）。
- 全新物理 Apple Silicon Mac 实机安装及真实手机经 Tailscale Serve 浏览器漫游人工体验。

## 2026 年 12 月 29 日早期记录（M7 完整收口）

产品功能截至 `890b4bfc`（在 M1 基线 `e5a6ce17` 之上合入三方能力蓝图 `e56313e8`、跨页待处理聚合与固定会话 `dd7d7c8b` / `cdcc2fa2`、轻量变更通知信号 `f2483314`、工作台导航与问答索引增强 `8de5be13`、目录身份与组合故障加固 `6d9ee7ef` 及复审缺陷修复 `890b4bfc`）。下列结果来自本机一次性无中断实测复验，计时用于后续对比，不能作为不同硬件的统一性能承诺。

| 检查 | 结果 |
| --- | --- |
| 工具链和静态检查 | Blood 0.0.26，27 项依赖离线核验通过，`./start.sh check --offline` 检查通过，lint 0 问题。工作区 419 项测试全部通过（另含 MCP 7 项独立测试），无跳过 |
| 独立服务与变更通知 | 单实例锁、请求幂等、回执丢失、进程强杀恢复均通过。新增 `watch` 轻量通知验证：空闲零流量、跨客户端变更推送（无审批 seal 泄露）、断线游标补读、重启 `seq=0` 合帧保真、残留字节安全断连与 8 监听上限隔离且不阻塞常规 RPC |
| 跨实例冲突与组合故障 | `fault_recovery_test.py` 通过：双独立实例私密目录隔离、APFS NFC/NFD 与大小写别名并发写入冲突拒绝、重命名后待批写入安全拒绝、SIGKILL 后备份、`session_index` 损坏时 `maintenance doctor`（退出码 5）与 `service` 均拒绝启动、备份恢复后正常重启。单测另覆盖双向重命名父子互斥、符号链接/不可读/移走中间目录祖先链互斥与 `SimFs` 满盘（ENOSPC）+ 崩溃回滚 |
| 前台实窗与跨端验收 | `./start.sh test --offline --window` 一次性无中断退出码 0 通过（用时 6 分 21 秒）：系统简体拼音预编辑/候选确认/取消、序号 4 关窗续跑与重连对账、`@`/`/` 菜单与草稿保护、独立 zsh 终端两种关闭顺序、窄窗深色编辑、断连重启、草稿写盘失败拦截与另存、暂停强杀跨端继续、队列撤回、归档原文引用、逐项复核与备份恢复全部通过 |
| 真实窗口输入 | 100 次 Unicode 按键，从事件投递到辅助功能返回完整文本：P50 为 6.59 毫秒，P95 为 7.11 毫秒，最大 20.11 毫秒 |
| 工作台与导航增强（离屏/单测） | 覆盖跨页待处理提醒与零待办无常驻文案、固定会话去重与并发竞态、草稿铅笔指示（含运行中布局、交接草稿、IME 预编辑与切会话保持）、底部停靠归档区按工作区折叠/限高滚动/内置分页且活跃列表持续同步、带具体对象名的确认弹窗与取消/Esc/断连无死锁、任务进度活跃耗时与暂停冻结及偏好开关、空框历史提问不抢非空草稿、宽窗左侧问答索引短线/悬停预览/减少动态效果跳转/按分支书签隔离/文件页自动隐藏与缩放适配 |
| 离屏绘制 | `render_load.py`（1120 × 760 @1x，1,680 行 + 120 KiB 预览）：中文、英文、停止反馈 P95 分别为 3.178、4.757、3.481 毫秒，峰值 145 个节点 |
| 本地数据库 | `durable_load.py`（v7 schema）：最近 32 条消息查询 P95 为 0.084 毫秒，停止确认 P95 为 5.162 毫秒。八路 120 KiB 预览中断后两次恢复均完整，通过一致性和外键检查 |
| 本机打包、签名与独立解包实测 | `./start.sh build --offline` 产出 9 个 arm64 二进制、`AmazMe.app` 与 `AmazMe-macOS-arm64.zip`。`codesign --verify --strict --deep`、`shasum -a 256 -c` 与 `bundle_test.py` 全部通过（核验 9 个可执行文件仅依赖系统库，受限 PATH 独立目录启动、两次关窗重连服务 PID 不变、停服并恢复离线副本通过） |

**本轮未覆盖的路径（明确排除在已验证结论之外）**：
- 真实付费模型 `deepseek-flash` 端到端验收（`--live`）：按本轮离线边界未调用收费接口（规划于 M8 获取当次费用授权后复跑）。
- 干净机器上的 Developer ID 签名、公证、升级回退与卸载流程（规划于 M15）。
- M7 新增视觉控件（宽窗左侧问答索引悬停提示、右键书签、底部归档停靠区）目前通过离屏 `ui.Scene` 布局/无障碍与单测验证，尚未编写独立的前台鼠标点击端到端脚本。

## 从日常任务开始

| 使用路径 | 已经可以做的事 | 需要知道的边界 |
| --- | --- | --- |
| 编程助手 | 在桌面或终端提交任务，检查工具读取和搜索的结果，对写入、编辑和 Bash 请求逐次审批，插话、排队、撤回或停止 | 使用 `deepseek-flash`。Bash 使用系统沙箱，命令可能改动多个文件，不能自动撤销 |
| 持久运行 | 关窗不影响服务。审批、澄清和手动暂停都能跨进程重开。动作可由桌面、交互终端与无头客户端查看。阅读历史、查看用量和定位消息都不派发模型任务 | 关窗与强制结束服务有不同后果。模型调用中断后需手动重试，无法判断结果的写入会阻止同范围后续写入，直至核查 |
| 复核与交付 | 持续目标有独立只读复核、分项依据、退回理由、文件版本与历史结论。可以手动复查当前版本，查找登记成果和核对快照 | 验收只覆盖记录的依据。没有持续监控所有磁盘文件。外部编辑器和命令造成的其他变化不会进入原生撤销历史 |
| 协作 | 委派只读成员，按前置条件执行任务图，或为可写作者创建单独的 Git 工作树。每个作者有独立会话和审批 | 对话分支共享目录。工作树整合一次一个已有 UTF-8 文本文件，拒绝覆盖冲突。不会代替用户解决冲突、提交 Git 或删除工作树 |
| 会话与工作区 | 按项目分组，筛选待处理项，查找含归档的正文，引用原文或文件行，用 `@` 选路径、`/` 选命令，分支、交接、手写摘要，查看已暂存和未暂存的 Git 差异 | 引用保留选取时的快照。按需搜索已提交的用户和助手消息，不含内部审核提示、工具参数与推理。敏感模式筛查只能识别常见格式 |
| 本地扩展 | 使用项目或实例的 Markdown 技能和模板，按次批准本机 stdio MCP 发现与调用 | 当前没有 Pi 的 JS 运行时、插件加载器、远程网页或跨设备同步。项目配置不会自动启动其他进程 |
| 交付与恢复 | 直接运行应用或解压本地 ZIP。停服后诊断、校验备份和恢复到新实例，支持并行的本机实例 | 本机签名，未公证。备份含对话和文件快照，按敏感明文保存。钥匙串、草稿、MCP 配置和项目目录不在备份中 |

## 手动核对工作台

1. 打开一个允许使用的本地项目。确认左下角没有常驻连接标签。顶部项目与会话共用一行，日常操作有中文提示，空闲输入区只占一行文字与工具栏。
2. 输入 `@` 查找文件或输入 `/` 浏览操作，按 Esc 关闭候选。只编辑草稿，保留输入。重开后核对原草稿。
3. 在“设置”中进入“本地检查”，选择测试工程并开始。重新打开窗口后核对结果。小目录可能在关窗前已经完成，严格的关窗续跑验收使用下方测试屏障。
4. 真正的审批、任务图、消息撤回、逐项复核和文件修改使用测试实例验收。普通助手报告的步骤与服务调度的任务图有不同含义，见[运行时契约](runtime.md)。

## 复验方法

完整命令与执行顺序见[阶段交接](handoff.md#复验顺序)。首次构建需要能取得锁定依赖，随后可离线复验。

- [服务测试](../../native/qa/service_test.py)直接操作独立进程与本机套接字，覆盖回执丢失、重复提交、慢客户端、进程中断、旧停止请求与目录身份变化。
- [桌面测试](../../native/qa/desktop_test.py)只向验证过的测试进程投递按键。关闭窗口时由独立客户端核对服务进度和清单。系统简体拼音选中时会验证预编辑、候选确认与取消，不自动切换输入法。失焦时测试停止。
- [跨端测试](../../native/qa/offline.py)在新目录使用禁用钥匙串的服务和合成模型回执，核验暂停与继续、退回消息、任务清单和依赖结果、归档引用、复核记录及备份恢复。测试只在临时工作区创建文件。
- [模型通信](../../native/qa/transport_test.py)在临时目录生成证书并使用回环地址，覆盖不受信任证书、错误主机、分片、截断、异常状态、重定向和超时。[本机模型链路](../../native/qa/local_model_test.py)联验服务、模型进程、流式计划、工具回传、预览、用量和重启。发行二进制不会接受测试端点。
- [压缩包测试](../../native/qa/bundle_test.py)检查校验文件、签名、体系结构及动态库路径，使用独立目录、受限 PATH 启动应用，两次关闭窗口并确认服务 PID 未变，再停服并恢复离线副本。当前验证使用同一台 Mac，无全新系统安装结论。

## 实际模型与测量范围

真实模型验收另行运行，使用隔离的临时项目，需要钥匙串中可用的 DeepSeek 凭据，并会产生费用。[主说明中的入口](../../README.md#验收)列出对应脚本。在切换到 Blood 直接调用系统 libcurl 前，已用官方接口跑过模型读取和写入、拒绝写入、目标修复与只读复核、澄清和恢复、并发成员与依赖汇总、撤销与重做、双作者整合与冲突。更换通信实现后使用本机 TLS 回归。跨端暂停、新增的逐项验收记录、检索与负载使用可控本地输入复测。后续收费验收需要单独核对当次授权和预算。

[负载程序](../../native/qa/durable_load.py)单测持久化层。它构造 1,000 轮对话、2,000 条历史消息和 3,001 条事件，分开测量查询、提交、派发和停止。八条已领取的任务交错提交各 120 KiB 的合成回复，强制终止进程后两次重开，均须保留全部内容和中断状态。这项测试只测存储层。实际服务最多同时调度 4 个编程工作进程。

[离屏绘制](../../native/qa/render_load.py)使用 1120 × 760 逻辑点、1 倍缩放，在短对话与 32 条已加载消息加 120 KiB 预览下，分别采集 100 次中文、英文和本地停止操作。测量包括界面事件、布局、绘制、同步像素读回，排除输入法、网络、持久化和服务确认。

[窗口驱动](../../native/qa/window.swift)测量连续 100 次 Unicode 按键从投递到辅助功能读到完整文本的时延。它还会对照草稿，验证自动折行、真实换行及滚出可见区域的文本。屏幕实际呈现时间与完整 VoiceOver 使用流程仍需独立评估。
