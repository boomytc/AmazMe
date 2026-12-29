# AmazMe

AmazMe 是 macOS 上的 Blood 原生编程工作台。[架构](docs/blood/architecture.md)和[运行时契约](docs/blood/runtime.md)说明产品边界。产品源码、依赖清单和验证入口在 `native/`。系统窗口与平台 ABI 是适配边界，业务逻辑归 Blood。测试驱动和开发构建工具不进入产品进程。

## 开发和验收

- 在 [workspace.blood](native/workspace.blood) 锁定的工具链上工作。通过 `BLOOD` 指定本机编译器。以锁中公开的 BloodlineUI 提交和本机编译器的 `share/skill` 为准。
- 运行 `./start.sh check`、`./start.sh test`。改动原生视图、输入、进程边界或重连时，使用 `./start.sh test --window` 在前台验收。只使用本次创建的私有实例和临时工作区。说明未覆盖的路径及实际副作用。
- UI 遵循 BloodlineUI 的可见对齐、文字基线和原生交互。真实模型验收使用 `deepseek-flash`，区分离线合成测试和真实调用。不要将凭据、个人标识、机器路径、运行记录或模型输入提交到仓库。
- AmazMe 只管理自己的实例。不要改动 Pi 的安装、进程、端口、存储或凭据，不导入旧库。保留 LICENSE 中两方的 MIT 归属。
