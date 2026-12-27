# AmazMe

AmazMe 是面向个人的本地 AI 编程工作台。Electron 客户端和浏览器共用本机服务和插件页面，每个会话有独立的工作进程。工作台默认隐藏多人协作入口，关闭 Radius、SSH 和公网地址插件。已有的显式插件配置与设备策略仍然生效。

## 从源码启动

macOS 客户端需要 Apple Silicon、macOS 26.2 或更高版本和 Xcode。服务需要 Node.js 26.15.1 或更高版本。首次在仓库根目录运行以下命令。

```sh
export PATH="/opt/homebrew/bin:$PATH"
node -v
npm ci --ignore-scripts
npm run hydrate:model-data
npm run build
./start.sh run --build
```

桌面构建首次下载锁定版本的 Electron，需要联网。构建产物位于 `apps/electron/build/AmazMe Dev.app`，从访达打开时会在当前仓库内启动本机服务。

模型目录已就绪时可跳过联网获取步骤，用 `npm run check:model-data` 检查。后续可用 `./start.sh run` 打开 AmazMe Dev，应用缺失或版本变化时会自动构建。修改桌面端代码或图标后加上 `--build`。如果后台服务已经运行，先保存工作并停止对应实例，再启动以加载新的服务端代码。

| 目的 | 在仓库根目录运行 |
| --- | --- |
| 只构建 Electron 客户端 | `npm --prefix apps/electron run build` |
| 仅启动默认服务，获取浏览器登录链接 | `./start.sh server` |
| 在前台调试服务 | `./start.sh dev` |
| 查看客户端、服务与端口 | `./start.sh status` |
| 启动独立实例 | `./start.sh server --pi demo` |
| 查看或停止独立实例 | `./start.sh server --pi demo status` 或 `./start.sh server --pi demo stop` |
| 仅停止默认服务 | `./start.sh server stop` |
| 退出客户端并停止本地 AmazMe 服务 | `./start.sh stop` |

默认实例使用 `127.0.0.1:8899`。登录链接包含本机所有者凭据，请勿分享。首次进入后选择模型供应商，创建项目并指定工作目录。使用在线模型时，请求会发给所选供应商。思考强度按供应商和模型分别保存在当前浏览器中，旧版仅按模型名保存的记录不会自动套用。

## 配置与数据

AmazMe 可与 Pi Roam 并行运行。工作台语言可单独设置。正式版和 Dev 版使用同一个黑底白色 A，Dev 版右上角带有 DEV 标签。需要分开两套工作数据时，请使用不同的实例名。

| macOS 默认位置 | 内容 |
| --- | --- |
| `~/.config/amazme/server/default/` | 默认实例配置和插件 |
| `~/.config/amazme/plugins/` | 各实例共享的插件 |
| `~/.config/amazme/mcp.json` | 机器级 MCP 服务 |
| `~/Library/Application Support/AmazMe/pis/default/` | 会话、登录状态和本地通信文件 |
| `~/Library/Application Support/AmazMe/Electron/` | 桌面端浏览器数据 |
| `~/Library/Logs/AmazMe/pis/default/logs/server.log` | 服务日志 |

### Agent 指令、技能和提示词模板

- 每台机器优先使用 `~/.config/amazme/AGENTS.md`。只有在 AmazMe 目录中没有匹配的指令文件时，才会查找 `~/.config/pi/`。已选文件为空或无法读取时，不会改用 Pi 的指令。项目中的 `AGENTS.md` 仍按原顺序加载。
- 同名技能或模板优先使用项目版本。每一行按从左到右的顺序查找，保留第一个同名项。现有 Pi 文件无需迁移。

| 来源 | 技能 | 提示词模板 |
| --- | --- | --- |
| 项目 | `.amazme/skills` → `.pi/skills` → `.agents/skills`（从工作文件夹逐级向上到 Git 根目录） | `.amazme/prompts` → `.pi/prompts` |
| 个人 | `~/.config/amazme/skills` → `~/.config/pi/skills` → `~/.agents/skills` | `~/.config/amazme/prompts` → `~/.config/pi/prompts` |

机器级 MCP 独立配置，旧的 `~/.config/pi/mcp.json` 不会自动导入。请只迁入确认需要的服务。项目的 `.pi/mcp.json` 默认关闭。

## 可选面板

在「插件」中选择「添加插件」，输入下表中对应目录的绝对路径，确认安装。两个目录可以分别添加，安装后在「我的插件」中管理。目录是插件来源，移动前请先移除该来源。

| 插件目录 | 安装后可用 |
| --- | --- |
| [Goal Dashboard](apps/roam/examples/goal-dashboard) | 在当前或历史目标中展开验收分析，查看证据状态、剩余额度和审核打回次数 |
| [Swarm Board](apps/roam/examples/swarm-board) | 查看蜂巢和提及关系图、回放消息、保存或重置本机默认布局 |

升级后，原有的 Swarm 关系图、回放和本机默认布局由 Swarm Board 提供。安装后沿用已保存的布局。未启用时，当前协作仍可用自然语言调整本轮概览。停用或移除面板不会停止任务，也不会清除历史和证据。

「AmazMe」分组保留随附的 Goal、Swarm、Rewind 和 Artifacts。要隐藏增强视图，只需停用「我的插件」中的对应面板。自定义视图可参考[页面扩展接口](apps/roam/docs/ui-extension-points.md#amazme-session-panels)。

新会话的 `/goal` 默认使用 `quick`，按验收项和证据检查结果。使用 `--review standard` 时，团队任务、多项验收或涉及文件变更等情况会触发独立审核。使用 `--review strict` 时，每次申请完成目标都要经过独立审核。已有目标及会话中保存的审核设置继续生效。

## 恢复与清理

- **恢复备份**　在新实例中选择本机备份文件夹。恢复会替换整个实例。请保留原实例和备份，确认新实例的会话及文件可用后再处理旧数据。
- **回退对话**　在空输入框中连按两次 Esc 查看历史版本。默认只回退对话。选择恢复文件时，先核对预览，范围包括整个 Git 仓库中已跟踪和未忽略的文件，可能涉及其他会话。可以撤销上次文件恢复。推送、安装和数据库写入等外部操作无法随之撤销。
- **管理产物**　浏览器内登记只保存关联。移除登记、归档或删除会话都会保留磁盘文件。只有通过检查的本会话专属临时文件才能在 macOS 上单独移入废纸篓。

## 产品版本

[VERSION](VERSION) 保存 AmazMe 的公开版本 `YY.MMDD.R`，按北京时间（`Asia/Shanghai`）的正式发布日期编号。2026 年 12 月 27 日前两版依次为 `26.1227.1`、`26.1227.2`，2027 年元旦首版为 `27.0101.1`。

1. 准备候选时执行 `./start.sh prepare-version`（或 `npm run version:prepare`）。只查询 `origin` 上的 AmazMe 正式标签 `vYY.MMDD.R`，同日取最大序号加一。脚本核对最新正式标签所指提交的 `VERSION`。四位序号可能与旧时分重名，仅在该提交包含 `apps/electron/version.mjs` 时计入。查询失败、版本不符或日期回退时停止，本地缺少远端对象时先同步标签。
2. 将 `VERSION`、根目录和 `apps/electron` 的 `package.json` 以及根 `package-lock.json` 一起提交。`./start.sh version` 离线核对并显示版本。依赖就绪后，构建、启动和测试都只读取本地版本。跨日或他人已发布新版本时重新准备。
3. 正式发布后才将对应源码提交的同名标签（如 `v27.0101.1`）推到 `origin`。重复准备、仅本地的标签、预发布标签和构建次数均不占号。

启动脚本、「关于」和 macOS 的 `CFBundleShortVersionString` 保留日期前导零。npm、锁文件和本地桌面包的 `CFBundleVersion` 使用按段去掉前导零的数字版本，例如 `27.101.1`。按三段整数比较，年、月日分别补足两位和四位即可还原。Pi Roam 包、插件协议和内部库沿用各自版本。

## 开发

运行 `./start.sh check` 和 `./start.sh test` 检查代码并执行测试。Roam 组件测试需要 Chrome 或 Chromium，未自动找到时可用 `CHROMIUM_BIN` 指定可执行文件。设置 `PI_ROAM_BROWSER_TESTS=1` 可额外运行整页浏览器用例。详见[测试指南](apps/roam/docs/testing.md)。

图标的 A 路径在 [amazme-mark.ts](apps/roam/src/api/v1/shared/amazme-mark.ts) 中，安装 librsvg 后运行 `node scripts/brand-icons.mjs` 可重新生成原生与 Web 资源。

参见 [Electron 客户端](apps/electron/main.ts)、[服务与插件](apps/roam/README.md) 和 [跨平台目录](packages/env/docs/paths.md)。本仓库基于 Earendil 的 Pi Roam 1.11.0，保留插件 API、包名和内部路由。上游文档中的可选功能可能在个人模式下关闭。版权与许可见 [MIT 许可证](LICENSE)。
