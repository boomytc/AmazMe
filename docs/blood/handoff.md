# AmazMe 阶段交接

更新于 2026 年 12 月 29 日。**M7 已完成离线实现与验收，准备进入 M8。** 当前产品可以在 Apple Silicon Mac 上使用。继续时先读本页，再按任务查看[演进蓝图](blueprint.md)、[验收与边界](acceptance.md)、[工作台](workbench.md)、[运行时](runtime.md)、[架构](architecture.md)和[路线图](plan.md)。[早期实验](experiments.md)里的旧版本仅供追溯。

**产品方向**　AmazMe 是全栈 Blood 探索项目。以 Pi、Pi Durable 和 Pi Roam 为能力参照，优先让真实编程任务从发起一直走到可核实的交付。当前用原生实现独立演进，旧插件和协议不作为兼容目标。

## 下次从这里开始

1. 本地 `main` 是唯一集成分支。先执行 `git status --short --branch -uall`、`git log -8 --oneline`、`git worktree list`。本阶段没有推送。重构前参考点为 `3dca7d99`。旁边的 `AmazMe-before-blood` 保留原有未提交工作，禁止当作临时目录清掉。
2. 检查 [workspace.blood](../../native/workspace.blood) 和 [package.lock](../../native/package.lock)。本次使用 Blood `0.0.26` 和 BloodlineUI [`a0a0a769`](https://github.com/boomytc/BloodlineUI/commit/a0a0a76957a969b543a4b62d9f5e464d1e0404cd)。收尾已核对公开仓库 HEAD。下一次升级需重新核对，不直接改依赖缓存。
3. 运行 `./start.sh status` 查看目标实例。离线状态是允许的。现成产物在 `native/build/`，本地应用为 `AmazMe.app`，ZIP 为 `AmazMe-macOS-arm64.zip`，另有同名的 `.sha256`。构建产物被 Git 忽略。在干净检出中先用 `./start.sh build`。
4. 需要在本机运行时，用 `open native/build/AmazMe.app` 或 `./start.sh dev --folder "$PWD"`。首次发送前确认模型可以看到的工程和上下文。已有 AmazMe 专属钥匙串项目时，日常使用可沿用现有配置。新机器按[使用手册](../../README.md#使用)配置。
5. 开发和验收使用临时实例。已有用户实例可能有排队任务和待确认写入，不要用它做故障注入、收费试验或清理。收尾只释放本次创建的进程和文件。

## 本轮已经交付

| 使用场景 | 当前路径 | 可定位的提交 |
| --- | --- | --- |
| 原生底座 | 25 个 Blood 包、桌面与 8 个辅助程序。应用独立运行，无 Electron、Node、WebView 或旧插件 ABI | `2a59f50f` `324f27bb` `6a751ba5` |
| 持久任务 | 单写服务、实例锁、两套数据库、命令去重、进度回看、关窗续跑、停止和重启恢复 | `399e1bdd` `286cd3d0` `3e8587fe` |
| 编程和操作授权 | 模型流、文件和 Git 检查、逐次批准、Bash、MCP、Markdown 技能与模板、交互终端和无头命令 | `100db10a` `0b1ec5bd` `97f31c29` `9a83d03d` `e2684a1a` |
| 连续工作 | 目标、提问、证据复核、用量、插话、排队、撤回、暂停、分支、摘要和交接 | `f9baeaca` `c5084f97` `6ff628ed` `87f0e56c` |
| 协作与文件 | 只读任务图、依赖汇总、独立 Git 作者、逐文件整合、版本审批、撤销重做、成果快照和手动 PTY | `9a7e1182` `25e60dfa` `d2e09936` `64377229` `e62270db` |
| 工作台 | 单行导航、跨页待处理聚合提醒、按需固定会话、草稿铅笔指示、归档底部停靠分组与内置分页、对象名删除/归档确认、任务耗时冻结与偏好开关、空框历史提问、宽窗左侧问答索引与分支书签、Markdown、拖选、文件补全与异常关闭保护 | `83b79a6a` `e1dd0e43` `dd7d7c8b` `cdcc2fa2` `8de5be13` `890b4bfc` |
| 事件与故障加固 | `wire`/`service`/`client` 轻量变更通知信号与空闲 `poll(2)` 零轮询监听、目录重命名双向父子互斥、APFS NFD/NFC 与大小写别名归一化、跨实例冲突与满盘/损坏/强杀/迟到回执组合恢复 | `f2483314` `6d9ee7ef` `890b4bfc` |
| 交付与恢复 | 本机签名应用与 ZIP、schema v7（`session_index`）离线诊断、验证备份、恢复到全新实例、离线负载测试 | `96325683` `7bcd04d2` `e42a6e0a` `dd7d7c8b` `cdcc2fa2` |

### 如何判断离目标还差多少

下表按三类使用任务组织后续验收。现阶段未对三款上游产品做逐版本、逐功能的对照测试。

| 参照 | 应持续复验的任务 | 目前还缺的证据 |
| --- | --- | --- |
| Pi | 在一个新的真实工程查错，引用文件、使用技能、修改代码、运行测试、复核差异、撤销与恢复 | 更多工程类型和长任务的成功率、成本及失败分布。单一供应商无法证明不同模型之间行为一致 |
| Pi Durable | 插话、撤回、审批、暂停、关窗、重启与中断后重新接手同一任务 | 更长时间的并发压力，以及断电、磁盘故障、异常写入和迟到回执的组合恢复 |
| Pi Roam | 同时管理多个项目和会话，跨端定位待处理工作，分支、交接、协作、查看证据和交付 | 跨页提醒、固定会话、长时协作与全新机器部署。当前跨端指同一台 Mac 上的桌面、终端和命令行 |

## 下一轮先处理什么

M7 核心能力（跨页待处理提醒、按需固定会话、轻量变更通知信号、工作台导航增强及复杂目录与组合故障加固）已完成离线验证并落库。前台独占窗口验收（`./start.sh test --offline --window`）与打包解包复测（`bundle_test.py`）因后台无独占前台桌面环境尚未在本轮执行，恢复可用前台后须补跑一次。后续按[演进蓝图](blueprint.md)推进：

| 优先级 | 当前缺口与入口 | 完成条件 |
| --- | --- | --- |
| 1　M7 前台与解包补测 | [桌面测试](../../native/qa/desktop_test.py)、[跨端测试](../../native/qa/offline.py)与[压缩包测试](../../native/qa/bundle_test.py) | 在独占前台窗口环境下跑通 `./start.sh test --offline --window` 与 `/usr/bin/python3 -B native/qa/bundle_test.py native/build/AmazMe-macOS-arm64.zip`，核实真实窗口焦点、中文输入法、宽窗问答索引交互与归档停靠区 |
| 2　M8 统一多模型层与模型管理 | 新增 `native/providers/`，演进 `vault`、`model`、`agentdb`（v8）与底栏「模型·强度」弹层 | 落地 OpenAI/Anthropic/Gemini/DeepSeek/兼容/本地协议、多模态图片预览、上下文与余额监测、自动会话命名及空框输入预测，并通过本机回环 TLS 模拟测试 |
| 3　发布前的真实模型复验 | `deepseek-flash` 真实调用路径 | 有当次费用授权后，在隔离样例上重新跑官方 `deepseek-flash` 的读取、拒绝、批准、工具回传、关窗恢复和用量核对。不要把开发项目发给模型做验收 |

### 再往后

- 加强多成员返工与过期交付处理，明确任务版本、失效传播、合并后复验。现有独立作者只支持逐个整合基准中的已有 UTF-8 普通文件，冲突保留现场。
- 验证不同显示缩放、高对比度、完整 VoiceOver 和长回复连续选择。已提交的正文支持跨段拖选，表格、列表、跨消息与跨屏自动滚动选择仍有限制。
- 在干净的 Mac 上验证安装、升级、失败回退与卸载，正式分发前补 Developer ID 签名和公证。不要把同机解压验收写成独立机器安装结论。
- 与 Pi、Pi Durable、Pi Roam 的对照按具体用户任务逐项做。现有版本专注本机单用户编程工作台，仅接入一个模型。旧 JS 插件兼容、远程 Web、多设备同步和其他供应商均未交付。新增方向需根据实际需求安排。

## 开发约定

- **架构**　产品自有运行时代码用 Blood，复用 BloodlineUI 与官方包。系统 UI、图形、PTY 绑定、系统 libcurl 和钥匙串工具是平台边界。Shell 用于开发构建，Python 与 Swift 用于测试。旧 Node、Electron 目录和 npm 门禁已经退役。保留 [LICENSE](../../LICENSE) 两方 MIT 归属。
- **数据**　只操作 AmazMe 自己的实例，不共享 Pi 的安装、进程、锁、端口、数据和凭据。模型密钥不进命令行参数、测试记录、对话和 Git。真实调用只用 `deepseek-flash`，先核对授权范围和成本。离线测试不冒充真实调用。
- **交互**　以使用结果验收。服务连接正常时不占位置，异常时直接弹窗。低频操作放入管理、悬停、键盘焦点和提示。工作台和终端的自绘图标统一在[可编辑 SVG](../../native/icons/sheet.svg)与 [Blood 路径](../../native/icons/paths.blood)更新，保留中文辅助功能名称。应用图标源文件在 [mark.svg](../../native/mac/mark.svg)。对话标题、进度和输入区共用对齐基线。
- **修正**　先用状态机、类型和模块职责消除错误路径，再用自动测试拦住回归。系统焦点、中文输入法、窗口实际关闭和真实落盘需要操作系统层实测。文档只保留理由和判断边界。
- **协作和提交**　按 [仓库约定](../../AGENTS.md)工作。遵循 `atomic-commit`，每个可独立验证的结果单独复核差异、精确暂存、检查暂存区后提交。标题采用类型和简短中文摘要。多人并行先明确文件边界，独立副本只交付经核对的补丁。最终集成在本地 `main`，默认不推送。收尾保留用户数据、历史工作树、必要缓存和可运行产物。

## 遇到的问题和处理方法

| 现象 | 处理方法和回归位置 |
| --- | --- |
| 关窗后工作丢失，重连又重复执行 | 服务持有任务。客户端先保存草稿和原命令号，同号同参只取原回执。分别验证关窗、正常停服和强制结束进程。见 [service_test.py](../../native/qa/service_test.py) |
| 旧的“允许一次”批准了重做后的相同内容 | 预览凭据包含本次尝试号。派发再核对版本，终端刷新短码，禁止用旧短码重试。[审批边界](../../native/agent/approval.blood) |
| 写完文件后尚未提交回执就中断 | 尝试状态先落盘，结果未知时拦住冲突写入。检查文件、外部服务和残留执行器后再核实。观察到的文件内容不能证明所有副作用已结束。[中断实验](experiments.md) |
| 同一目录的不同拼写绕开互斥 | 核对目录身份，归一化尾斜杠、点路径和系统别名。选项目、首次发送、文件预览、批准和派发都要守同一边界。[目录绑定](../../native/desktop/mention.blood) |
| 退回队列有两条同文输入，或回执覆盖刚键入的草稿 | 绑定消息 ID、队列版本、分支和运行。确认时再核对草稿代次。[队列测试](../../native/qa/queue_test.py) |
| 草稿写入失败仍然关窗或发送 | 先保存再派发。关闭失败保留窗口，允许重试或在安全条件下另存明文副本。强杀无法保护内存里的输入。[保存边界](../../native/desktop/draft_store.blood) |
| 中文候选确认时误发送，或组合文字叠加 | 预编辑独立于持久草稿，确认和取消优先由输入法处理。使用系统简体拼音走候选、回车、Esc 和真实换行。[桌面测试](../../native/qa/desktop_test.py) |
| 靠近标题栏的图标可见却点不到 | macOS 顶部约 32 点会拦截拖动。原生控制和可点击导航分开，避免回退到空白提示行。检查 600 × 520、824 点分界和常用宽窗。[布局](../../native/desktop/layout.blood) |
| 生成时阅读位置跳动，折行后复制错文本 | 用消息、段落和字节位置恢复阅读锚点。代码与表格基于原文摘要定位，按钮过期就放弃复制。[阅读位置](../../native/desktop/reading_position.blood)与[原文复制](../../native/desktop/markdown_grid.blood) |
| 计划被重复画出或误作完成证明 | `update_plan` 只提供当前步骤。依赖调度和目标证据由服务分别持有。普通进度清单不增加执行权限。[进度测试](../../native/desktop/progress_tests.blood) |
| 前台验收报失焦或窗口变化 | [Swift 驱动](../../native/qa/window.swift)核对 PID、可执行路径、前台状态和唯一窗口。先确认辅助功能与按键投递权限，等可独占前台的时段重跑。脚本不自动切换输入法。勿移除校验，也不要向其他进程投递 |
| 离线验证意外联网，或复测了旧应用 | 首次先缓存锁定依赖。两个负载测试共用[隔离缓存](../../native/qa/offline.py)。`test` 只重建命令行二进制，应用和 ZIP 须再运行 `build`，最后验证解压副本 |

## 复验顺序

从仓库根目录执行。首次没有依赖缓存时将第一条改为 `./start.sh check`。如果本机工具链没有被发现，设置 `BLOOD` 指向 0.0.26 可执行文件。前台测试会打开临时窗口，期间保留测试窗口焦点。

```sh
./start.sh check --offline
./start.sh test --offline --window
/usr/bin/python3 -B native/qa/durable_load.py
/usr/bin/python3 -B native/qa/render_load.py
./start.sh build --offline
/usr/bin/codesign --verify --strict --deep native/build/AmazMe.app
(cd native/build && /usr/bin/shasum -a 256 -c AmazMe-macOS-arm64.zip.sha256)
/usr/bin/python3 -B native/qa/bundle_test.py native/build/AmazMe-macOS-arm64.zip
```

只有后台可用时执行 `./start.sh test --offline`，单列未覆盖的窗口用例。任何 `--live` 测试都不属于上面的离线流程。如果最后一组跨端测试因失焦中止，恢复可用的前台环境后可单独运行 `/usr/bin/python3 -B native/qa/offline.py native/build`。具体证据与测量口径见[本轮验收](acceptance.md)。

## 可以直接用于下一轮的任务

> 阅读 `docs/blood/handoff.md` 与 `docs/blood/blueprint.md`，核对本地 main 和测试基线，如具备独占前台窗口环境先补跑 M7 的 `--window` 与 `bundle_test.py` 复验；随后按蓝图启动 M8（Blood 原生统一多模型层、模型管理、上下文与额度监测、图片预览与输入预测）。保持全栈 Blood、BloodlineUI、自绘 SVG、草稿和审批保护，不修改 Pi，不调用收费模型，不推送远端。
