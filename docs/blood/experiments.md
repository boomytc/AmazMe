# M0 设计验证

这是历史实验记录。下述 0.0.25 工具链只用于复验 M0。当前产品使用 Blood 0.0.26，开发和验收请从[阶段交接](handoff.md)进入。

2026-12-29 · macOS 27.3 · arm64。这里记录的是决定架构所需的最小实验。验证程序只读写临时样本，不启动 AmazMe 或 Pi Roam，不调用外部模型。

## 复验

在仓库根目录执行。如果编译器放在同级 BloodlineUI 的本地工具链目录，可先设置 `export BLOOD="$PWD/../BloodlineUI/.blood/toolchains/0.0.25/blood"`。组件仍从锁定的 Git 提交获取。需要 [Blood 0.0.25](https://github.com/anomalyco/blood/releases/tag/v0.0.25)、macOS 编译工具、Bash、Git、sqlite3 和访问公开依赖的网络。通过 `BLOOD` 指定编译器，或将对应的 `blood` 放入 PATH。

```sh
bash docs/blood/checks/verify.sh
```

[验证入口](checks/verify.sh)读取[测试清单](checks/package.blood)的工具链版本，在单独的 HOME、包缓存和编译数据库中执行。用[依赖锁](checks/package.lock)核验来源，运行检查、测试与构建，然后对本次创建的子进程注入中断。退出清理临时目录。测试用的原生 UI 只在 `test_deps` 引入，不进入存储探针。

## 1. 独立消费 BloodlineUI

固定 [BloodlineUI fcb45e7](https://github.com/boomytc/BloodlineUI/tree/fcb45e79e9185cf0020afb6af03b0be02a6d441d/packages/kit) 的公开 Git 包，路径 `packages/kit`。用同一个界面样例做版本对照。

| 组合 | 结果 |
| --- | --- |
| Blood 0.0.25 + 固定提交 | 公开依赖获取、检查、lint、原生构建及场景交互通过 |
| Blood 0.0.26 + 同一提交 | 获取成功，加载检查失败。套件未直接声明 `ui.tokens`，`forms.blood` 中的 `form_advanced_search` 回调另有可变借用报错 |
| Blood 0.0.26 + BloodlineUI 本地提交 `a0a0a76` | 以本地 Git 依赖独立构建通过，本项目 3 项测试与 40 次中断均通过。使用同一套件源码在临时工作区联测，含组件库测试共 12 项通过 |

0.0.26 的适配提交在套件清单中声明了空能力集与直接依赖 `ui.tokens`，`form_advanced_search` 增加 `Msg: std.Storable` 约束。验证时公开仓库仍指向 `fcb45e7`。项目测试数量受工具链和依赖加载方式影响，比较时只认同一批用例。

首轮以可独立获取的版本为准。升级时先选择新的 BloodlineUI 固定提交，再在隔离目录同时更新编译器、标准包与锁文件，重跑本页和组件库验收。禁止在依赖缓存中临时改库。[0.0.26 发布说明](https://github.com/anomalyco/blood/releases/tag/v0.0.26)列有不兼容变化，单纯拉取成功不能代替编译和交互验证。

[工作台检查](checks/workbench_tests.blood)加上依赖自带测试共 8 项通过，其中本项目 3 项。

- 在 380 和 960 pt 宽的场景中，两侧各留 16 pt。验证允许、拒绝、确认的矩形在可视范围内，用指针和键盘事件分别走两种决定。未明确选择时无法提交。
- 替换审批 ID 或修订号后旧操作失效，重复操作不能改变已提交的拒绝。这里验证的是本地交互状态，服务端幂等仍需单独证明。临时改成“未选即第一项”后，审批测试按预期失败。
- `ui.doc.Document` 读取包含中文、换行、组合字符和 emoji 的正文，拒绝旧版本编辑，撤销和重做后正文正确。

使用 `ui.Scene`、`FakeShell` 和 `OutlineText` 注入事件，未验证实际字体、窗口、系统输入法、屏幕阅读器或 GPU 帧率。不能据此认定原生编辑器已可交付。

## 2. 事务与文件之间的中断窗口

[存储探针](checks/crash.blood)使用官方 [bsqlite](https://github.com/anomalyco/blood/blob/v0.0.25/pkg/bsqlite/README.md) 写入固定命令、顺序事件和操作状态。对每次实际写连接，先读回 WAL、同步级别 FULL、外键开启和 fullfsync 开启四项设置。子进程在指定边界报告后阻塞，驱动发送 SIGKILL 并核对退出原因。每次使用新的临时目录。

| 中断位置 | 重开后命令数 | 顺序事件 | 操作状态 | 测试文件 | 通过 |
| --- | ---: | --- | --- | --- | ---: |
| 第一次事务提交前 | 0 | 无 | 无 | 不存在 | 8/8 |
| 命令提交后 | 1 | requested | prepared | 不存在 | 8/8 |
| 标记开始，尚未写入 | 1 | requested → started | started | 不存在 | 8/8 |
| 写完文件，尚未登记回执 | 1 | requested → started | started | 已写入 | 8/8 |
| 完成回执提交后 | 1 | requested → started → done | done | 已写入 | 8/8 |

对已提交的 32 组重复发送同一固定命令，确认状态未增加，已经写过的文件在外部修改后没有被覆盖。40 组均通过独立 SQLite 完整性与外键检查。另在一次性副本中把第一次提交提前到中断点之前，验证脚本检测到多出的命令、事件与操作并退出失败。

**结论**　第三、四行的数据库状态相同，现场相反。只凭持久记录无法决定能否重做。运行时须将中断的写入归入待核实，并阻止冲突操作。详见[恢复规则](runtime.md#权限与故障恢复)。

**尚未证明**　固定命令去重不等于恢复调度已经实现。不同命令号的冲突、服务重启、仍存活的工具、断电、磁盘满、损坏日志、兼容迁移和真实模型请求均在[后续里程碑](plan.md)验收。

## 3. 空能力集能限制什么

在独立的 0.0.25 临时工作区做了三次编译对照。内核包声明 `caps: []`，另一个调用包声明 `.Fs`。这是一次性编译实验，不在上面的重跑脚本内。

| 内核声明与调用方 | 观察 |
| --- | --- |
| 内核函数声明 `needs { std.sys.Fs }` 并使用 `Fs.exists`，外层给它提供文件系统 | `check` 和 `build` 都通过 |
| 同一函数增加一个不持有文件系统服务的普通调用方 | 编译拒绝调用，报告 `service_wiring` |
| 改为内核包自己 `provide { std.sys.SystemFs }` | 编译拒绝提供服务，提示缺少 `.Fs` |

因此空能力集能拦住内核自行接入系统文件服务，却不能单独证明内核无 I/O。M1 需要在不声明 `needs`、不提供系统实现的普通函数中调用所有决策与归约入口，同时约束参数为领域数据。把同样的文件访问注入该路径应触发编译失败。此检查针对依赖方向，不代替不受信任进程的权限隔离。
