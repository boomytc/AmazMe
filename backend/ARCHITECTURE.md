# Python 后端的模块与所有权

后端通过仓库内的 `amazme-backend` 源码运行。执行契约见[本机方案](../docs/python-backend-plan.md)，客户端职责见[依赖说明](../docs/python-backend-ts-deps.md)。业务状态与持久化由 Python 拥有。

`profiles.locations` 统一解析产品根、用户资源和默认 profile。`bootstrap.local` 是所有本机客户端唯一的初始化与 start-or-attach 入口，Host 独占同一规范目录。桌面选择后台运行时保留窗口进程与 Host，明确退出或空闲关闭时等待 Host 和受管进程停止；Web 与 SDK 可连接显式启动的后台。Web 启动直接使用 Python `web` 入口，终端只保留后台管理命令，业务自动化由 HTTP/WS 与 Python SDK 承担。运行时只使用当前源码，不捕获或协商构建版本。连接入口只核对 profile、进程实例和实际就绪状态；源码修改通过停止后台后重新启动生效。产品面向个人本机使用，不迁移旧产品目录或退休字段；SQLite 内部 schema 演进使用前向版本迁移自动备份升级。运行资源由当前后端定位，不存入产品 profile。账号库只归当前 profile 所有，初始化时显式创建；缺失时拒绝读取，不从旧配置重建。

模型目录读取和价格快照属于 `ai.pricing`；已保存单价的纯计算属于 `ai.usage`。会话统计由 `sessions.policy.usage` 对完整持久记录汇总，客户端只呈现结果。该纯闭包由结构检查约束，不能经目录读取进入文件 I/O。

Host、会话和执行库使用各自的版本化 DDL 建库。`platform.sqlite_schema` 提供前向版本迁移框架（迁移前经 SQLite Online Backup 自动生成 `.bak` 备份并在原子事务中推进版本）与 O(1) 版本、核心表和 DDL 指纹快速开库校验；完整 `PRAGMA integrity_check` 与全表反序列化作为按需 `verify()` / `verify_integrity()` 检查。WAL checkpoint 或 `VACUUM` 合法缩容不触发 `storage_blocked` 503。Host 库（v3）通过 `pending_tasks` 索引支撑 O(active) 活跃任务聚合。

## 模块

| 模块 | 职责与入口 |
| --- | --- |
| `shared` | 无业务含义的严格模型基类、错误和值语义 |
| `platform` | 私有文件与锁、UDS 传输、资源定位；资源描述在 `resource_manifest.py` |
| `profiles` | profile 身份、配置和路径；定位会话库不加载存储实现 |
| `contracts` | 按数据域拆分的公开 DTO 与真实 IPC envelope；不加载服务、目录快照或数据库 |
| `ai` | 中立请求、模型目录、定价、推理与供应商协议；认证使用调用方提供的值 |
| `accounts` | 私有账号库（Fernet 静态加密落盘，持久化 profile 在 macOS 优先用 Keychain 托管密钥，其余平台或临时 profile 回退 `0600` 密钥文件，兼容旧明文自动升级）、配置、OAuth 和按 provider 隔离的非阻塞刷新所有权；保留 Pi 的供应商请求身份 |
| `sessions` | 纯动作与决策、单 writer、持久意图、审批、事务结果、上下文溢出自动压缩和会话操作 |
| `agent` | 驱动同一持久会话动作；产品 prompt、工具集合、faux 与模型边界转换 |
| `execution` | Supervisor、唯一执行库、进程归属与事件驱动回收、纯工作区工具内联快路径（`execution.inline`）与 OS 级内核沙箱（`execution.sandbox`）；隔离执行与协议操作共享同一监督器和准入锁 |
| `workspaces` | 工作区路径、授权目录校验与文件摘要、冲突和恢复 |
| `features` | 资源、技能、记忆、排程、插件包、产物、工具元数据与导入导出的纯规则或文件操作 |
| `host` | profile 代际、持久投递、客户端绑定、工作区元数据、只读会话缓存及完整产品用例 |
| `interfaces` | HTTP/WS、私有进程 API 和页面 boot（已移除 `/api/v1/rpc`）；事件驱动 WebSocket 长轮询、解析、认证、调用与呈现 |
| `sdk` | `from amazme_backend.sdk import Client`；只连接现有 Host |
| `bootstrap` | 命令分派与 Host、worker、Supervisor 的构造、能力注入和服务启动 |

完整模块归属、公开入口、允许依赖、纯闭包和进程创建所有者以 [architecture.json](architecture.json) 为准。`features` 各子域分别检查；内部调用使用具体契约模块，公开数据总入口 `amazme_backend.contracts` 和插件入口 `amazme_backend.plugin_api` 保留。

```mermaid
flowchart TD
    Clients[Web / Electron / Python SDK] --> Interfaces[interfaces]
    Interfaces --> Host[host 产品用例]
    Host --> HostDB[(Host SQLite)]
    Host -->|持久投递 / IPC| Worker[agent 会话驱动]
    Worker --> Sessions[sessions 操作与事务]
    Sessions --> SessionDB[(会话 SQLite 单 writer)]
    Worker --> Product[agent prompt 与工具装配]
    Product --> AI[ai 中立模型协议]
    Worker -->|纯工作区工具 inline| Inline[execution.inline]
    Worker -->|execution.client / IPC| Supervisor[Supervisor]
    Supervisor --> ExecutionDB[(执行 SQLite)]
    Supervisor -->|execution.sandbox| Tools[沙箱 shell / PTY / MCP / 插件 / Codemode / SSH]
    Contracts[contracts / shared] -. 数据与校验 .-> Host
    Contracts -.-> Sessions
    Contracts -.-> AI
    Contracts -.-> Supervisor
```

## 三条调用路径

SDK 将公开契约参数经 HTTP 发给入口适配器。Host 用例完成准入、代际和绑定检查，持久登记投递后经 IPC 找到会话 worker。SDK 不加载 profile、账号库、会话存储或供应商实现。

worker 从会话操作取得下一动作。产品层使用已绑定的 MCP/插件目录、请求选项和上下文构造中立模型请求，账号所有者在调用前以无锁快路径或按 provider 隔离锁解析凭据；`ai` 只转换模型协议和流结果。结果转换回原会话数据后提交给同一会话事务，不另建 Agent 循环或内存业务真相；流式 preview 经节流合并并以 `PRAGMA synchronous=NORMAL` 降低写放大，事件流经进程内信号唤醒 WebSocket 长轮询实时推送；遇到上下文溢出时执行单次自动压缩并重试。

工具动作按隔离边界分流：纯工作区工具（`read_file`、`glob`、`grep`、`write_file`、`edit_file`、`apply_patch`、`git_diff`、`tool_output`）经 `execution.inline` 在受控线程池内联执行，跳过 Supervisor `OpenEpoch`/子进程冷启动，同时保留审批检查、工作区授权边界、写前检查点与异常恢复 `EffectHold` 屏障；`shell`、PTY、MCP、插件、Codemode 与 SSH 经 `execution.client` 进入原 Supervisor，由监督器先持久登记归属与意图再经 `execution.sandbox` 放行受限子进程。worker 将观察回送会话，Host 不直接写会话库。Host 查询只使用会话公开读取能力（带 TTL/LRU 与 inode 校验的只读连接缓存），跨域元数据读取使用装配时注入的明确只读查询。

## 状态与资源

Host、会话 worker、Supervisor 分别拥有自己的数据库。保留稳定请求/调用 ID、参数摘要、`host_epoch`、`worker_id`、`execution_epoch`。unknown 不自动重放，同 ID 查询不再次执行，迟到结果不能改写新代际或未知事实。

取消受理、调用结果和真实资源退出分别结算。清理失败保留重试屏障。PTY、MCP、插件和开发服务按会话与监督器归属管理（`service-runner` 采用 `SIGCHLD` + `select` 事件驱动，无高频 `psutil` 忙轮询），不随页面断开、一次回复结束或 worker 空闲回收而关闭。文件 API 与审批约束各自入口；`shell`、PTY、MCP 与插件子进程统一经 `execution.sandbox` 进入 OS 级沙箱（macOS 使用 `sandbox-exec` Seatbelt，Linux 使用 `bwrap`），默认禁写且显式阻断读写 profile 目录、`accounts`、IPC 及常见敏感凭据目录，仅放行工作区与授权路径；不支持平台在 `strict` 模式下 fail-closed 拒绝执行，在 `best_effort` 模式下诚实报告 `unsupported`。

普通会话维护复用不运行业务循环的 validation worker。分支首次准备失败后，监督器通过装配时注入的 Host 只读事实核对该分支仍未准备完成，并确认历史所有者均为已退出的 validation worker，才允许重新构造分支副本。已有业务所有者的会话继续要求原存储存在，不因维护重试而重建丢失的业务状态。

## 结构与交付检查

```bash
backend/.venv/bin/python backend/tools/check_architecture.py
backend/.venv/bin/python backend/tools/verify_imports.py
backend/.venv/bin/python backend/tools/export_contracts.py --check
```

结构检查递归扫描 Python 子包，覆盖绝对/相对导入、别名、父包初始化、重导出、函数内、TYPE_CHECKING 和可确定的动态导入。延迟导入不豁免跨域回环；进程创建、exec、生命周期操作与继承锁也受同一清单约束。结构检查与 `export_contracts.py --check` 契约漂移校验均已接入 `npm run check:workspace`，只读检查不安装环境或启动服务。核心不变量回归测试常驻于 `backend/tests/`（使用标准库 `unittest`）。

第一层用轻量契约、显式请求值、私有持久化模块和装配时注入能力排除反向业务依赖。第二层用递归结构检查与独立进程导入检查拦截绕过。源码资源定位使用 `platform/resource_manifest.py`；gate、远端 daemon、模型快照、Codemode helper 与页面资源均从当前源码定位。编译缓存指纹只决定是否重新编译，不参与运行时准入。客户端对网络断开做有限重试，契约或归属错误直接呈现；连接失败不持续占用等待状态。

`backend/contracts/public-exports.json` 固定具名公开声明，防止契约搬迁后模块仍可导入、其中某个公开类型却消失。模型调用的 prompt、工具、认证与协议转换由显式请求值和模块边界约束。供应商兼容性按实际改动做临时验收或真实模型评测，不将本地替身视为真实服务证据。

常规 Pyright 同时检查 `backend/examples/sdk` 的 Python 示例，使公开调用签名的迁移遗漏进入现有类型检查。

实际运行、faux、真实供应商、TCC 与 SSH 各自证明对应范围。资源状态以 `backend/tools/resource_census.py` 的本次 scope 和退出码为准。
