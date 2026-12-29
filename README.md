# AmazMe

AmazMe 是面向 Apple Silicon Mac 的原生编程工作台。应用、命令行、后台服务、任务调度、持久化与检查器都在 [Blood 工作区](native/workspace.blood) 中构建。界面采用 [BloodlineUI](https://github.com/boomytc/BloodlineUI/tree/a0a0a76957a969b543a4b62d9f5e464d1e0404cd/packages/kit)。

## 快速开始

准备 macOS 开发工具和 Blood 0.0.26。可用 `BLOOD` 指定可执行文件，或将编译器放入 PATH。第一次从 [package.lock](native/package.lock) 获取公开依赖。

```sh
./start.sh build
./start.sh dev --folder "$PWD"
./start.sh status
./start.sh ctl list
./start.sh stop
```

本地检查会列出文件的相对路径、大小、SHA-256 和例外。点一行可展开详情。关窗后，后台继续当前任务。重开工作台查看结果。要立即取消任务，用“停止检查”。`stop` 单独关闭实例服务，中断的只读任务下次启动会重试。

默认实例是 `dev`，数据保存在 `~/Library/Application Support/AmazMe/native/v1/dev`。用 `AMAZME_NATIVE_INSTANCE` 设置另一实例名，或把 `AMAZME_NATIVE_HOME` 指向独立的空目录，权限为 0700。程序不连接旧服务，不读取旧库。

## 验收

```sh
./start.sh check
./start.sh test --offline
./start.sh test --offline --window
```

无头验证使用独立临时目录，包含真实服务、命令行和扫描器。前台验收额外需要 macOS 辅助功能及按键投递权限。保持测试窗口前置，预先选中系统简体拼音可覆盖候选确认和取消。脚本不会更改输入法。测试驱动使用系统 Python 和 Swift，产品无需这些解释器。

[架构](docs/blood/architecture.md) · [运行时](docs/blood/runtime.md) · [工作台](docs/blood/workbench.md) · [验收计划](docs/blood/plan.md) · [早期实验](docs/blood/experiments.md)

[MIT 许可证](LICENSE) · Earendil Inc. · AmazingBoom / AmazMe Contributors
