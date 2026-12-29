# 编程助手命令行

从仓库根目录启动服务。下面的 `amazme_agent` 是当前终端里的 Bash 或 Zsh 函数，调用同一个本机实例。命令输出为每行一条 JSON，帮助和诊断走标准错误。

```sh
./start.sh start
amazme_agent() { ./start.sh ctl agent "$@"; }
amazme_agent help
amazme_agent status
```

`configured` 表示是否有模型凭据。需要配置时，运行 `./start.sh auth` 并在隐藏输入提示后粘贴 DeepSeek 密钥。避免把密钥直接写进命令、会话、脚本或终端历史。下面的 `send`、`retry`、`delegate` 和批准后续执行会调用真实的 `deepseek-flash`，按供应商用量计费。获得的工具结果会作为上下文发送给模型。请先选择允许读取的项目。

## 查看实例用量

使用 `amazme_agent usage` 读取本机实例最近 24 小时的 Token 用量。可传入 `24h`、`7d`、`30d` 或 `all`。前三项为滚动时段，两端均包含在内，按每次模型请求的开始时间计入。时间戳为 Unix 毫秒。

`usage.input` 和 `usage.output` 是已经核算的输入与输出量。每次调用只计一次，包含独立复核、子任务和归档会话。父会话的汇总值不再重复计入。`settled` 是已核算的请求数，包含本机派发失败且确认用量为零的请求。`pending` 是进行中的请求数，`unconfirmed` 是已经结束但用量未确认的请求数。两者都不计入合计。后续收到用量回执时再入账。读取不联系模型服务，也不代表账户总账、余额或金额。

## 第一次任务

```sh
amazme_agent create "$PWD" --session demo --title '导出检查' --id open1
amazme_agent send demo '只读检查当前目录，找出导出入口，并给出文件依据。' --id first --budget 24000 --rounds 8
amazme_agent watch demo
```

`create` 需要已存在的绝对目录。首次提交会绑定目录身份，重命名或替换目录后应重新选择。省略会话和请求 ID 时，普通命令自动生成。指定 ID 时使用 1 至 96 位英数字、下划线或短横线，避开内部成员前缀 `member-`。

`send` 的确认只代表服务已经接收。查看 `view.phase` 和 `messages` 判断结果。`watch` 在生成期间输出带累积 `view.preview` 的更新快照，到达待批准、待核实或终态时返回。用消息 `seq` 对齐历史，预览只显示一次，最终消息取代预览。关闭观察或窗口不会停止运行。用 `watch demo --after 12` 从已见位置继续看，数字换成上次收到的 `seq`。

正文为单独的 `-` 时，从标准输入读取 UTF-8，保留换行，最多 32,768 字节。总请求仍受帧长度限制。使用 `send ... --branch NAME` 可拒绝误送到已切换的分支。

```sh
printf '%s\n' '对照当前实现。' '列出仍未验证的边界。' | amazme_agent send demo - --id second
amazme_agent show demo
amazme_agent list
```

请求 ID 在会话内唯一。连接断开且未收到确认时，用**相同 ID 和相同参数**重试原命令。重复操作返回原回执，参数不同则冲突。如果无法确认，先查看会话。新的 `retry` 会启动新的计费运行。

## 操作权限与中断

如果 `view.phase` 为 `approval`，先看 `view.pending` 中的工具、参数、目标和预览。核对后从这次回复读取 `view.run`、`view.pending.id` 和 `view.pending.seal`。以下大写参数均需换成实际值。批准和拒绝是二选一的操作。

```sh
amazme_agent show demo
amazme_agent approve demo RUN CALL --seal SEAL --id approve1
amazme_agent deny demo RUN CALL --seal SEAL --reason '请只读取项目' --id deny1
```

普通读取可自动推进。写入、编辑和命令执行需经过预览与单次批准。执行时若预览已超过 30 分钟，服务会保留任务并重新生成预览，请重新查看和确认。拒绝会把结果交还模型。不要批准不熟悉的命令。任意 shell 命令可能影响整个当前系统用户可访问的资源。

| 目的 | 命令 |
| --- | --- |
| 立即提出补充要求，在下一次可用的模型边界送达 | `amazme_agent steer demo RUN '补充要求'` |
| 当前答复后继续 | `amazme_agent followup demo RUN '后续任务'` |
| 停止指定运行和未完成的子任务 | `amazme_agent stop demo RUN` |
| 确认已取回一份退还草稿 | `amazme_agent take demo 0 '草稿原文' --branch main --run RUN --draft-version N`，使用 `show` 当前的 `view.branch`、`view.run` 和 `view.draft_version`，空运行省略 `--run` |
| 显式重试已停止、失败、中断或额度受限的运行 | `amazme_agent retry demo RUN --id retry1 --budget 36000` |
| 已核实不确定的写入或命令 | `amazme_agent resolve demo RUN CALL --seal SEAL --reason '真实核查结论'` |

停止之后，未送达的输入保留在 `view.drafts`，索引从 0 开始。先另存原文再用 `take` 确认取回。出现 `unknown` 时，先核对文件、进程、外部系统和残留影响，确保旧执行器已经不能继续修改目标，再提交核查结论。核查命令只记账，不重做、不撤销操作。未核实的写入会阻止冲突写入。

## 暂停、等待信号与继续

普通任务和独立作者都可在排队、生成答复、准备工具或执行工具时申请暂停。把 `RUN` 换成当前 `view.run`。暂停命令号也是本次等待的标识，可由命令行自动生成。

```sh
amazme_agent pause demo "$RUN" --id wait-for-data
amazme_agent watch demo
```

收到暂停回执后，`view.pause_id` 非空表示请求已记录。等 `view.phase` 到达 `paused` 后才可继续。在途的任务会先返回结果，暂停后不占用执行进程，重开服务仍会等待。已经批准但尚未派发的写入会失去原授权，继续时须重新预览和批准。如果先遇到问题、审批、终态或需要人工核查的写入，则按该状态处理，暂停请求到此结束。不会自动重发中断的模型调用或未知结果的写入。只读成员、任务图、等待子任务、手动撤销与工作树整合期间不支持暂停。

从最新视图读取 `PAUSE_ID`。以下三种操作只选择一个。

```sh
amazme_agent resume demo "$RUN" "$PAUSE_ID" --id continue-once
amazme_agent resume demo "$RUN" "$PAUSE_ID" '新文件已到，请先读取它。' --id signal-once
amazme_agent stop demo "$RUN"
```

直接继续会从原步骤恢复。附加说明会保留已完成的工具结果、取消尚未派发的旧操作，把说明作为用户消息一次性加入对话。说明也可用 `-` 从标准输入读取。继续可能引发计费的模型调用，信号不提供写入权限。停止会结束该次运行。同一操作和命令号可安全重取回执，再次暂停需要新的暂停命令号。使用旧等待标识无法唤醒同一任务的下一次暂停。

原始请求中，`pause` 和 `resume` 的 `expected` 都必须是运行号，`resume.call` 必须是本次 `view.pause_id`，`resume.text` 是可选说明。信号由本机调用者发出，服务不会轮询文件或订阅外部事件。

离线进程验收使用已缓存的依赖和固定工具链。测试在临时目录编译禁用了凭据读写的服务，只使用两个可控读操作和一次写入预览。不会编译或启动模型网关。

```sh
/usr/bin/python3 -B native/qa/pause_test.py
/usr/bin/python3 -B native/qa/pause_test.py --window native/build
```

## 分支、历史、摘要和归档

多端同时操作时，可以在 `fork`、`handoff`、`switch` 上用 `--from main` 指定来源分支。在 `send`、`compact`、`delegate`、`goal` 等命令上使用 `--branch main`。提交前若其他客户端已切换分支，服务会拒绝这条命令。桌面和交互终端会自动绑定可见分支。无头命令省略来源时，使用服务收到请求时的当前分支。

```sh
amazme_agent show demo --offset 0
amazme_agent fork demo alternative --at 7
amazme_agent switch demo main
amazme_agent show demo --branch alternative
amazme_agent compact demo '截至当前的已核实进展、未决事项和限制'
amazme_agent rename demo '导出逻辑复核'
amazme_agent archive demo
amazme_agent list --archived
amazme_agent restore demo
```

`fork` 默认从末尾分叉并切到新分支。`--at` 指定当前分支可见的消息 `seq`，不能截断一组工具调用。分支共享历史前缀和工作目录，文件不随对话分叉。`compact` 使用本人提供的摘要作为后续模型上下文起点，旧消息保留。归档前需结束活跃运行。

`show` 返回最近一页，页内从旧到新，`more` 表示还有更早消息。翻页时把已取条数作为 `--offset`，同时传首次取得的 `--after SEQ`，会话变化导致冲突时重取第一页。`list` 也支持 `--offset`。

## 跨会话查找正文

```sh
amazme_agent search '导出条件'
amazme_agent search '导出条件' --after NEXT
amazme_agent search '导出条件' --session demo
amazme_agent locate SID BRANCH SEQ
```

`search` 默认查找本机当前实例的会话，包含已归档会话。按消息写入顺序从新到旧匹配。中文按原文包含匹配，英文字母不区分大小写。搜索词去掉首尾空白后不能为空，输入上限为 256 个 UTF-8 字节。只搜索已提交的用户和助手正文，跳过内部成员会话、推理、工具参数和回执、临时预览与草稿。不读取凭据库。常见密钥形式会被过滤，这项检查不能识别所有粘贴到正文的敏感信息。

一页最多命中 16 条。为保持交互流畅，每次读取也有扫描量上限。因此即使 `hits` 为空，仍可能有 `more=true`。此时保持搜索词和会话范围不变，用回复的 `next` 替换上例中的 `NEXT`。要查找后来新增的消息，从第一页重新开始。

每条命中包含会话标题、角色、匹配片段和来源。分支共享的消息只出现一次，指向最初写入它的分支。请用同一条命中的 `session`、`branch`、`seq` 分别替换 `SID`、`BRANCH`、`SEQ`。`locate` 的 `content` 是该条完整正文，保留原有换行。两条命令都不会切换分支、恢复归档、改变会话或调用模型。

## 时间线和交接

```sh
amazme_agent timeline demo
amazme_agent timeline demo --after 42
amazme_agent handoff demo next '已核查导出分支。后续只需确认空输入和失败返回。' --id handoff1
amazme_agent show demo
amazme_agent show demo --branch main
```

`timeline` 按会话序号递增返回最多 32 条记录。将示例的 42 换成上一页回复顶层的 `seq`，有 `more` 时继续翻页，追踪后续进展也沿用同一游标。时间线跳过流式正文，所以序号允许有间隔。它包含运行、审批、子任务进度和尝试状态，不展示提示词、工具参数、凭据或路径。旧记录标为 `legacy`，只展示原库能确认的信息。

`started` 和 `ended` 使用 Unix 毫秒时间。`input` 与 `output` 记录该次尝试的用量，`usage_known` 表示是否已经确认。迟到账单可能更新同一 `attempt`，统计时按该编号取最新记录。`used`、`reserved` 是当时的运行累计值，不能逐行相加。

`handoff` 需要空闲会话和未用过的分支名。新分支只带入人写的说明，原分支仍可查看和切回。会话的工作目录和目标不变，不复制旧运行、工具批准或已核验状态。交接本身不会调用模型。说明也可用 `-` 从标准输入读取。

模型上下文过长时，服务会保留当前任务、后续指令和最近的人写摘要，先缩短工具输出，再按完整调用组裁剪历史。查看 `view.context_note` 和 `view.context_bytes` 可了解最近一次请求的裁剪情况和上下文字节数。原消息仍可查看。自动裁剪不生成摘要，也不额外调用模型。若仅保留必要说明仍超出容量，请提供较短的 `compact` 摘要后再重试，或用 `handoff` 另开分支。

## 查找交付物

助手确认写入、编辑或撤销文件后，会把生成的内容版本自动登记为交付物。已有的已确认改动会在升级时补登记。工具预览、结果未知的操作和 shell 命令不会产生登记。

```sh
amazme_agent artifacts demo
amazme_agent artifacts demo --branch main
amazme_agent artifacts demo --change CHANGE
amazme_agent artifact demo CHANGE
amazme_agent verify_artifact demo CHANGE
```

默认按分支和项目相对路径显示最近一版。用 `changes[].id` 替换示例中的 `CHANGE`。`--change` 会列出该文件在同一分支内仍登记的各个版本。记录包含路径、来源运行和调用、时间、字节数以及 SHA-256 指纹。每页最多 32 条，用已读条数作为 `--offset`，同时传第一页的 `--after SEQ`。若提示记录已有更新，请重新读取。

`artifact` 返回登记时的正文 `content`，每次最多 16 KiB。若 `more` 为真，把回复的 `next` 原样作为下一次的 `--offset`。此处偏移按 UTF-8 字节计，服务会避开多字节字符的中间位置。

`verify_artifact` 只核验登记的相对路径，回复不含当前文件正文。读取成功时可对照 `current_version` 与登记版本。核验只反映读取当时的状态。

| `verification` | 含义 |
| --- | --- |
| `current` | 当前内容与所选版本相同 |
| `changed` | 内容指纹不同 |
| `missing` | 文件或下级目录已不存在 |
| `denied` | 目录身份改变、权限不足，或文件超出项目可读范围，例如链接或大于 1 MiB 的文件 |
| `error` | 读取失败或未获得可信结果 |

要从列表中移除一项，请指定它在该分支中的最新版编号。

```sh
amazme_agent unregister demo CHANGE --branch main --id unlist1
```

这会解除该分支同一路径下所有版本的登记，保留磁盘原件、改动历史和撤销快照。过期的编号不会移除较新版本。下次助手成功修改同一路径时，会重新开始登记。

## 创建独立作者，逐文件整合

在 macOS 上，先为干净的 Git 仓库根目录创建一个来源会话。来源和作者都是可写的普通会话。创建工作树和整合文件只执行本机操作，均须在来源会话里单独审批。每条命令中的会话号、运行号、工具号和审批标识都要从当前回执读取。

```sh
amazme_agent create /absolute/project --session source
amazme_agent isolate source --title "文档" --id create-docs
amazme_agent watch source
# 先核对 view.pending.preview。确认目录和副作用后，填入这次的标识。
amazme_agent approve source create-docs isolate --seal "$SEAL"
amazme_agent watch source
# 完成后从 view.authors 取得作者 SID。第二个作者须换一个命令号再申请。
amazme_agent show "$AUTHOR"
```

预览列出来源、基准提交、可写父目录、新建的同级目录和 Git 登记位置。批准后，系统 Git 以分离 HEAD 方式登记并签出已跟踪文件。不会复制未跟踪文件、会话消息、目标、凭据或实例配置，不会自动调用模型。提交中已有的项目说明仍随文件签出。工作树与来源共享 Git 对象和仓库配置，AmazMe 只接受有限的本地配置项，运行 Git 时关闭系统和全局配置、钩子、外部过滤器、网络和子进程。手工在其他程序里打开该目录时，其他程序可能使用共享的 Git 配置。

`view.origin` 和 `view.base` 给出作者的来源 SID 和基准提交。可以分别打开作者会话，使用普通的消息、文件预览、审批、Git 状态和差异。作者的写入限于各自独立的工作区。手工发起的模型请求仍按正常用量计费。作者完成且空闲后，在来源会话里申请整合。

```sh
amazme_agent integrate source "$AUTHOR" docs/guide.md --id import-docs
amazme_agent watch source
# 新审批标识来自这次的 view.pending.seal。拒绝时将 approve 改为 deny。
amazme_agent approve source import-docs integrate --seal "$NEW_SEAL"
amazme_agent watch source
amazme_agent artifacts source
amazme_agent changes source
```

只整合双方仍跟踪、未暂存、可读且不超过 1 MiB 的 UTF-8 常规文件，保留目标的权限。预览和执行时都会核对来源及作者的目录身份、Git 登记、提交、索引、路径和两侧文件版本。来源文件必须与基准提交完全一致，冲突须手工处理。整合不提交、不暂存、不合并分支。成功后可核验成果，按下节申请撤销。不支持批量覆盖、新增、重命名、删除、模式变更或二进制合并。

每个来源最多登记 64 个作者。创建限一般 SHA-1 Git 仓库根目录，系统须已安装 Apple Command Line Tools。上限为 20,000 个跟踪文件、128 MiB 跟踪内容及每条 Git 检查 4 MiB 输出，另有目录检查和执行时限。冲突、稀疏或部分签出、链接、子模块、敏感文件名、内容转换以及不受支持的仓库配置都可能被拒绝。父目录、仓库根和 Git 元数据须归当前用户并且其他用户不能写，带粘滞位的临时父目录除外。

如果服务中断，核对 `view.pending.preview` 中的目标和 Git 登记。若进入 `unknown`，检查磁盘后再按“操作权限与中断”一节执行 `resolve`。核查不会重放操作或补造成功记录。归档、拒绝和核查都不会自动清理已经生成的目录。保留所有需要的作者改动后，由使用者另行管理 Git 工作树。

可在仓库根目录运行 `/usr/bin/python3 -B native/qa/author_test.py native/build`。测试使用临时仓库、独立实例和本机构建产物，不请求模型，覆盖双作者并发、审批后版本变化、单文件成果和撤销，以及服务在已落盘未收回执时被强制终止。

## 手动修改单个文件

在空闲、可写的普通会话中，先读取准备修改的原文件。下例假定项目里已存在 `docs/note.md`，当前会话分支为 `main`。

```sh
amazme_agent request '{"op":"inspect","session":"demo","call":"read","text":"{\"path\":\"docs/note.md\",\"offset\":1,\"limit\":500}"}'
```

确认读取成功且 `more` 为 `false`，核对完整正文。把响应 `run` 中的 64 位小写 SHA-256 赋给 `OLD_SHA256`。若内容需要分多页读取，先按行拼接所有页，逐页核对版本不变。不要把页面片段直接当作整份文件。

```sh
amazme_agent revise demo docs/note.md "$OLD_SHA256" - --branch main --id update-note < revised-note.md
amazme_agent watch demo
# 核对 view.pending.preview 后，使用本次 view.pending.seal 批准。拒绝时把 approve 改为 deny。
amazme_agent approve demo update-note revise --seal "$SEAL"
amazme_agent watch demo
amazme_agent changes demo
```

`revise` 接受完整替换正文或标准输入 `-`。原文和新版各限 16 KiB，允许空正文、制表符和换行，保留 CRLF 和末尾换行。空输入会把已有文件改为零字节，仍须批准。路径必须是项目内不超过 512 字节的相对路径。拒绝新增、删除、同内容替换、敏感路径、非文本、符号链接和多重硬链接。

原始请求中的 `title` 放路径，`expected` 放原文的完整 SHA-256，`branch` 必填，`text` 放新版正文。服务会在准备预览及发布前再次检查项目、文件身份和原有版本。修改失败时重新读取并用新命令号申请。若仅丢失回执，用相同命令号和完全相同的参数重试。遇到 `unknown` 请先人工核查。手动修改及其审批、拒绝、撤销、重做均不发起模型请求。原始命令和确认后的版本快照保存在本地私有实例内。

在临时目录编译禁用凭据的测试工具后可运行离线验收。

```sh
(
  set -eu
  lab=$(mktemp -d /tmp/amazme-revise-test.XXXXXXXX)
  trap 'rm -rf "$lab"' EXIT
  /usr/bin/python3 -B native/qa/pause_test.py build "$lab/bin"
  /usr/bin/python3 -B native/qa/revise_test.py "$lab/bin"
)
```

## 查看和撤销文件改动

```sh
amazme_agent changes demo
amazme_agent preview demo CHANGE
amazme_agent undo demo CHANGE --branch main --id undo1
amazme_agent watch demo
```

`changes` 列出本会话各分支已确认的文件改动，每页最多 32 条，按最新在前排列，翻页参数与 `show` 相同。用 `changes[].id` 替换上例的 `CHANGE`。`preview` 展示历史改动的原版与新版，省略的大段内容会明确标出。每次改动的完整文件快照保存在本机实例数据库内，可能包含敏感内容。只有成功的 `write`、`edit`、`integrate`、`revise` 和 `undo` 会生成记录。Shell 命令、外部程序、启用快照之前的改动都不在此列。

`undo` 只会提出恢复请求。请核对 `watch` 返回的反向预览，确认当前版本、目标和恢复后的版本，再从该回复抄取本次的运行、调用与审批标识。

```sh
amazme_agent approve demo RUN CALL --seal SEAL --id confirm1
amazme_agent watch demo
amazme_agent changes demo
```

成功后会新增一条 `reverses` 指向原改动的记录，撤销该新记录即可重做。整个恢复过程不调用模型。仅可从当前分支撤销该文件最近一次已确认的更改，且文件必须仍与记录中的新版内容一致。新建文件会保留，不自动删除。审批期间有新改动时请重新查看。若执行中断且结果未知，先按上文的 `resolve` 步骤自行核实。核实不会补造成功记录。

## 只读任务计划

准备一个空闲的父会话。以下示例会按依赖启动只读模型任务，产生实际模型用量。前两项可同时进行，第三项需要两份前置报告。

```sh
amazme_agent plan demo - --parallel 2 --budget 60000 --rounds 6 --id review1 <<'TASKS'
source | 检查实现 | | 找到导出入口和约束，给出文件依据。
tests | 检查覆盖 | | 查看导出测试，说明实际覆盖范围。
compare | 交叉核查 | source,tests | 对照前两份报告与源码，指出证据不足的地方。
TASKS
amazme_agent graph demo
amazme_agent watch demo
amazme_agent show demo
```

每行依次填写编号、标题、依赖编号和任务说明。没有依赖时第三列留空。正文允许包含 `|`。也可直接传入 JSON 数组，例如 `[{"key":"source","title":"检查实现","depends":[],"task":"找出导出入口"}]`。每个计划限 1 至 12 项，允许先写后继任务，所有依赖必须存在且无环。编号使用 1 至 48 位英数字、下划线或短横线。标题最多 256 字节，任务最多 4096 字节，整组编码后最多 32768 字节。

并发默认 2，最高 4。默认总预算 120,000 token，每项最多 6 轮模型请求。总预算均分，每项至少分配 1,024 token。实际用量可能超过估计，后续任务还要检查剩余额度。只读成员不能写文件、调用 MCP、执行 shell 或再委派。

`graph.nodes` 按声明顺序展示任务和进度，`session` 是子会话编号。只有全部直接前置任务正常返回报告，后继任务才会收到这些报告的节选并启动。中断、失败、超限或单项停止会让下游进入 `blocked`，其他支路继续。计划收尾时，报告按声明顺序写入父会话，完整报告可用 `amazme_agent show 子会话编号` 查看。父会话不再自动请求一次模型。任务正常返回表示已收到报告，目标验收仍需单独进行。

运行中可按需选择单项取消或整体停止。

```sh
amazme_agent cancel_task demo review1 tests --id cancel1
amazme_agent stop demo review1 --id stop1
```

`view.plan` 保留最近计划的运行编号。以后发送普通消息也能用 `amazme_agent graph demo review1` 复查历史。丢失回执时沿用原 ID 和原参数重提。重新执行或修改依赖需提交新 ID 的计划，普通 `retry` 不会重放它。

## 目标与子任务

```sh
amazme_agent goal demo '必须说明导出条件，并给出本轮真实工具证据。'
amazme_agent send demo '检查导出逻辑' --id verify1 --budget 60000 --rounds 12
amazme_agent watch demo
```

目标持续生效，空闲时用 `amazme_agent goal demo ''` 清除。模型提交答复和验收项，执行项引用本轮的有效回执，独立只读助手复核。引用的 `read`、`write`、`edit` 文件以及复核助手读取的文件会在通过前再次检查内容指纹。目录、搜索和命令等其他结果依据已有回执复核，不会自动重跑命令。检查 `view.verified`、`view.evidence` 和 `view.rejections`。验收未通过或额度不足时，先查明剩余工作，再决定是否重试。

### 追溯验收证据

```sh
amazme_agent reviews demo
amazme_agent reviews demo --branch main --run run1
amazme_agent review demo 44
amazme_agent verify_review demo 44 0
```

`reviews` 按最新轮次在前列出当前会话各分支的验收记录，每页最多 16 条。若 `more` 为真，保留筛选条件并将 `next` 传给 `--after`。把示例中的 44 替换为目标记录的 `reviews[i].seq`，用 `review` 查看候选答复、目标和逐项检查。旧版未保留完整证据的运行没有验收记录。

在返回的 `reviews[0]` 中，`checks` 的 `answer` 项只检查答复本身，`result` 项的 `sources` 对应 `proofs[].id`。每份回执给出工具名、消息序号、摘录和文件下标。`files` 还包含复核者另外读取的文件，记录当时的预期版本和复查结果。可能含密钥的片段会隐藏。

`decision` 和 `reason` 是复核意见。即使意见为 `pass`，也要等最终 `phase` 为 `passed` 才算通过。`reviewing` 与 `verifying` 仍在处理中。退回、停止或中断时请查看 `detail`。

`verify_review` 的最后一项是 `files` 中从 0 开始的下标，只读核对该路径当前的内容指纹。`verification` 返回 `current`、`changed`、`missing`、`denied` 或 `error`。它不会向客户端返回文件正文、重跑原操作或改写当时的结论。

```sh
amazme_agent delegate demo '独立核查边界条件，只报告依据和限制。' --title '只读检查' --id read1
amazme_agent show demo
amazme_agent show CHILD_SESSION
```

在父会话的 `view.children` 查看成员 ID。`waiting` 代表正在等待子任务或复核。只读成员不能写文件、执行 shell 或再次委派。父任务预算包含成员和复核额度。`used`、`reserved` 属于本轮，`input`、`output` 为累计用量。未知账单保留预留，实际用量可能超过估算。默认每轮任务 120,000 token、24 次主模型请求，可用 `--budget` 和 `--rounds` 指定上限。

## 技能与提示词模板

以下命令仅在本机读取内容。发送任务时将 `expand` 换为 `send`，会调用模型。

```sh
amazme_agent resources demo
amazme_agent expand demo '/skill:review 对照测试检查修改'
amazme_agent expand demo '/prompt:compare "first example" second'
```

技能从项目的 `.amazme/skills/<名称>/SKILL.md`、`.agents/skills/<名称>/SKILL.md` 和当前实例的 `skills/<名称>/SKILL.md` 按序读取。模板从项目的 `.amazme/prompts/<名称>.md` 和当前实例的 `prompts/<名称>.md` 读取。项目内同名资源优先。目录和文件不能是符号链接，正文和展开结果均限 32 KiB。列表最多显示 128 项。

技能正文与补充要求分段拼接。模板可用 `$1`、`$2`、`$@`、`$ARGUMENTS`、`${1:-默认值}` 和 `${@:2:1}`。带空格的参数可加单引号或双引号。没有占位符时追加输入。只替换一次，模板内容不在本机作为命令执行。只在普通消息开头显式引用资源。请在发送前检查项目内的指令。

发送时按当时的文件内容展开并记录为用户消息。后续用原始指令和同一请求号重试，只返回首次回执。修改或删除模板不会改变已经提交的消息。

## 回答问题

主助手可用 `ask_user` 单独提问，等待必要的决定。`watch` 会停在 `question`。从 `show` 的 `view.question` 读取问题 `text`、可选建议 `options` 和问题编号 `call`。

```sh
amazme_agent answer demo RUN CALL '导出为 CSV' --id response1
```

把 `RUN` 和 `CALL` 换成当前运行和问题编号。回答会作为新的用户消息发给模型。过期问题、空白回答或附加审批凭据都会被拒绝。若无需继续，可用 `stop` 停止当前运行。

## 程序调用

```sh
amazme_agent request '{"op":"show","session":"demo"}'
printf '%s' '{"op":"show","session":"demo","after":12}' | amazme_agent request -
```

原始请求使用 [agent.Request](../agent/contract.blood)，写命令必须显式提供 `session` 与 `id`。不要传入模型凭据。退出码 0 表示读取或提交成功，1 表示服务拒绝或输出失败，2 表示本地输入错误，3 表示服务离线或确认超时。任务本身的完成状态请检查 `view.phase`。结束当前实例用 `./start.sh stop`。
