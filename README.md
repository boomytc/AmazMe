# AmazMe

面向 Apple Silicon Mac 的原生编程工作台。选择项目，描述任务，检查模型提出的文件修改和命令，再决定是否执行。窗口和命令行共享独立后台服务。关闭最后一个窗口，服务仍会继续处理任务，并在需要确认时等待你回来。

## 使用

```sh
./start.sh build
./start.sh auth
open native/build/AmazMe.app
```

首次构建需要 macOS 开发工具、[Blood 0.0.26](https://github.com/anomalyco/blood/releases/tag/v0.0.26) 以及访问公开依赖的网络。可用 `BLOOD` 指定编译器。锁定的 [BloodlineUI](https://github.com/boomytc/BloodlineUI/tree/a0a0a76957a969b543a4b62d9f5e464d1e0404cd/packages/kit) 直接从公开源获取。有缓存时可用 `./start.sh build --offline`。应用在本地签名，可以独立于源码和编译器运行。

构建同时生成 `native/build/AmazMe-macOS-arm64.zip` 和同名的 `.sha256` 校验文件。压缩包只含应用，解压后可从任意本地目录运行。当前使用本机临时签名，未做 Developer ID 签名和公证。替换运行中的版本前，先处理正在执行的操作，退出工作台并停止对应服务。关窗本身不会停止服务。

`auth` 以隐藏输入读取密钥，写入本机专用钥匙串项目。已配置时可跳过这一步。也可以在桌面“设置”中从剪贴板配置或更换密钥。按“确认保存”时才读取当前剪贴板。保存后请自行清理剪贴板。不要把密钥发到对话中。

编程助手使用 `deepseek-flash`，模型调用按供应商用量计费。任务、工作区指令、选取的历史和工具结果会发送给模型。只选择允许读取的项目。每个文件变更和 Bash 命令均需审批。命令可在项目内改动多个文件，只批准你理解的命令。

| 需要做什么 | 操作 |
| --- | --- |
| 处理一个项目 | ⌘O 打开项目，或运行 `./start.sh dev --folder "$PWD"`。Shift + 回车换行，可在设置中改为 ⌘ 回车发送 |
| 找到等你处理的任务 | ⌘⇧A 直达当前请求或筛选待处理会话。会话按项目分组，项目可单独折叠 |
| 查找以前的回复 | ⌘⌥F 查找当前实例的用户和助手正文，含归档。打开原文可核对会话和分支、复制原文或引用到当前草稿。查找和引用都不会发送消息 |
| 调整进行中的任务 | 在运行中插话或排队。停止针对当前运行，不会取消其他会话 |
| 暂停后再决定方向 | 普通编码任务可以在当前步骤返回后暂停。选“直接继续”保留草稿，或输入新说明并选“发送并继续”。服务重启后仍会等待。终端使用 `/pause` 和 `/continue` |
| 回答澄清问题 | “等待回答”时点“回答问题”，选择建议或自行填写，⌘回车发送。草稿会保留，回答不会批准工具操作 |
| 审核修改 | 打开“查看请求”，核对项目、工具、参数与内容，选择“允许一次”或“拒绝” |
| 持续目标 | 在会话中设定目标再发送任务。助手提交带证据的结论，由独立的只读成员复核 |
| 核对目标验收依据 | 打开“会话管理 → 验收记录”，逐轮查看检查项、退回原因、回执和文件版本。点“核对磁盘”只比较当前文件，不改写当时的结论 |
| 拆给多名助手 | 新项目选“任务计划”，已有会话选“会话管理 → 任务图 → 新建计划”。可填入项目分析示例，检查前置任务和并发数，再按 ⌘ 回车开始 |
| 分开尝试两个方案 | 点击标题下的分支或按 ⌘B。分支隔离对话历史，同一目录下的实际文件仍由双方共享 |
| 让两名作者分别改代码 | 在干净的 Git 仓库打开“工作区 → Git 变更 → 隔离开发”，预览并批准新工作树。从“会话管理 → 隔离开发”进入各自的会话，分别发送任务 |
| 接受作者的改动 | 在作者的 Git 差异中点“申请整合”，返回来源会话核对版本与差异。每次整合一个已有文本文件，冲突会中止。不会自动提交、暂存或清理工作树。[详情与限制](native/ctl/README.md#创建独立作者逐文件整合) |
| 追踪进度和用量 | ⌘⇧T 打开时间线，展开事件查看工具、成员、耗时和用量。服务离线时可从窗口重启 |
| 核对本机模型用量 | “设置 → 本机实例用量”可切换最近 24 小时、7 天、30 天和全部记录。终端输入 `/usage 7d`，无头命令为 `./start.sh agent usage 7d` |
| 将工作交给新分支 | 从时间线选择“交接”，填写新分支名与说明，⌘回车确认。只带入手写说明，保留原分支，不会调用模型 |
| 浏览文件与代码 | 选择“工作区”。⌘P 浏览文件，⌘⇧F 搜索，⌘⇧G 查看 Git 状态和未暂存差异。浏览不会调用模型 |
| 引用文件片段 | 在文本预览中点起始行，选择“附至草稿”。只附上当前看到的快照，带路径、行号和版本。发送前可撤回 |
| 整理助手的回复 | 表格按列对齐，窄窗按字段展示。可复制 Markdown、制表符分隔的单元格或原始编号列表。超出显示上限的表格保留原文 |
| 使用技能和提示词模板 | ⌘⇧K 打开技能，查看内容并插入草稿。终端可用 `/skills` 和 `/expand` |
| 查看历史与撤销 | 打开“工作区 → 历史”，确认版本和反向差异后申请恢复，批准后执行。撤销恢复记录可重做 |
| 找到交付文件 | 打开“工作区 → 成果”，查看交付时的正文、各次版本以及与磁盘的核对结果。解除登记不删除原文件与历史 |
| 只在本机核对目录 | `./start.sh dev --check --folder "$PWD"`，列出版本与例外，无模型调用 |
| 终端对话 | `./start.sh chat`，使用 `/help` 查看[输入、恢复与审批方式](native/console/README.md) |
| 无头运行 | `./start.sh agent help`，详见[命令行与审批](native/ctl/README.md) |
| 管理后台 | `./start.sh start`、`./start.sh status`、`./start.sh stop` |
| 备份和恢复 | 先停止服务，使用 `doctor`、`backup`、`verify` 和 `restore`。[操作方法与备份范围](native/maintenance/README.md) |

默认实例位于 `~/Library/Application Support/AmazMe/native/v1/dev`。用 `AMAZME_NATIVE_INSTANCE` 选择实例，或用 `AMAZME_NATIVE_HOME` 指定权限为 0700 的独立空目录。旧版会话、插件和 Pi 服务不参与运行。

`./start.sh status` 显示正在执行的目录检查和编程助手工作进程。挂起任务、等待批准和等待回答的会话不占用工作进程。在桌面按 ⌘⇧A 查看等待你操作的会话。

## 运行与恢复

- [服务](native/service)独占写连接，通过带本机凭证的 Unix socket 接受命令。两个客户端重提同一条命令可取回首次回执。草稿和未确认的请求号在桌面发出前保存。
- [助手核心](native/agentcore)和[持久化层](native/agentdb)管理分支、排队、工具、审批、子任务和用量。服务重启会恢复可重试的读取。中断的模型调用需主动重试。无法判断写入结果时，工作区写操作等待人工核实。
- 长会话会缩短过长的工具输出，按完整调用和结果组裁剪历史，优先保留当前任务、补充要求和手写摘要。裁剪时有提示，完整记录仍可查询。必要指令超限会暂停并等待人工摘要。
- [模型进程](native/model)使用系统 libcurl 的窄接口，协议、流式文本和工具解析由 Blood 实现。[本地工具](native/project)绑定目录和文件版本。[受限命令](native/command)默认禁止网络，限时限量。审批前的文件预览及命令描述不代表操作成功。

文件历史只记录成功的原生文件工具操作。完整快照保存在私有实例数据库内。新建文件不会被自动删除。命令行程序和外部软件造成的改动不在恢复范围内。

运行中的 Bash 命令超时、被信号中止或输出超限时，可能已经改动文件。MCP 请求发送后也可能丢失回执。这时助手会暂停并保留待核实的操作，阻止同一工作区继续写入。请查看文件和外部工具的实际状态，再记录核实结果。重新连接或重复批准都不会自动重跑该操作。

## 本地扩展

使用 [Markdown 技能和模板](native/ctl/README.md#技能与提示词模板)复用项目规范或常用请求。例如把审查要求写在 `.amazme/skills/review/SKILL.md`，在新消息开头输入 `/skill:review` 并补充任务。预览和插入只在本机完成，发送时才会把正文提供给模型。

按 [MCP 配置说明](native/mcp/README.md) 在实例私有目录登记本机原生 stdio 工具。首次运行没有默认服务。助手获取工具清单或调用工具都需要单独审批。所选项目内的配置不会自动启动外部程序。

## 验收

```sh
./start.sh check
./start.sh test --offline
./start.sh test --offline --window
/usr/bin/python3 -B native/qa/bundle_test.py native/build/AmazMe.app
/usr/bin/python3 -B native/qa/bundle_test.py native/build/AmazMe-macOS-arm64.zip
```

普通测试使用隔离临时目录。前台验收需要 macOS 辅助功能和按键投递权限，需保持窗口在前。选择系统简体拼音可以覆盖候选确认和取消。脚本不会更改输入法。测试驱动使用 Python 与 Swift。

以下路径随 `./start.sh test --offline --window` 一起验收，也可单独复验。程序在私有目录使用已缓存的依赖重建服务，移除凭据读写和模型程序，使用合成模型答复和真实本地文件。

| 场景 | 验收命令 |
| --- | --- |
| 暂停、服务退出、跨端继续、过期凭据 | `/usr/bin/python3 -B native/qa/pause_test.py --window native/build` |
| 归档原文检索、跨会话引用和草稿恢复 | `/usr/bin/python3 -B native/qa/history_search_test.py native/build --window` |
| 复核历史、备份还原、文件更改和只读核对 | `/usr/bin/python3 -B native/qa/review_test.py --window native/build` |

用 `/usr/bin/python3 -B native/qa/durable_load.py` 单独验证历史分页和进程恢复。它会临时编译持久化层的负载程序，构造 2,000 条消息，测量停止确认、读取和分支创建，写入八路 120 KiB 的合成回复后强制结束进程。两次打开同一数据库都要保留所有未完成回复，且不自动重试。结果只反映本机数据库负载。

仅在明确接受真实模型费用时，运行 `/usr/bin/python3 -B native/qa/live_test.py native/build --live`。同样的参数也适用于 `live_goal.py`（模板修复代码、运行测试、独立复核）、`live_history.py`（跨重启撤销和重做，可追加 `--window`）、`live_team.py`（并发双助手与有序汇总）、`live_plan.py`（两项并行读取与依赖汇总，可追加 `--window`）、`live_authors.py`（双作者分别改动、整合及冲突拒绝）、`live_question.py`（跨端回答问题）和 `live_window.py`（桌面拒绝写入）。

[架构](docs/blood/architecture.md) · [运行时](docs/blood/runtime.md) · [工作台](docs/blood/workbench.md) · [验收计划](docs/blood/plan.md) · [早期实验](docs/blood/experiments.md)

[MIT 许可证](LICENSE) · Earendil Inc. · AmazingBoom / AmazMe Contributors
