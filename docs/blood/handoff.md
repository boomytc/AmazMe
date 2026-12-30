# AmazMe 阶段交接

更新于 2026 年 12 月 30 日。**M0–M15 全路线图及本轮全量接实深度打磨（`ef5b208a` / `e1d02cc8` / `0c70dd24` / `dafcb869` / `c2b5a8b3`）已完成全部离线、多进程、双原生系统桥（`amazme-voice` / `amazme-ax`）、压测与 13 二进制严格签名打包验收。** 当前产品为 **29 个 Blood 原生包、13 个 arm64 Mach-O 原生可执行程序**与 `conversations.sqlite` v13 schema（471 项工作区 Blood 单测 + 8 项 MCP 测试全绿，0 lint），无 Electron、Node、WebView 或旧 JS 插件 ABI。本轮最新提交的前台实窗套件（`--window` 后半段）与 `bundle_test.py` 因运行期间桌面焦点被占用中止，待独占前台时补跑一次即可闭环。

## 下次从这里开始

1. 本地 `main` 是唯一集成分支。先执行 `git status --short --branch -uall`、`git log -10 --oneline`、`git worktree list`。本阶段未推送远端。重构前参考点为 `3dca7d99`。旁边的 `AmazMe-before-blood` 保留原有未提交工作，禁止当作临时目录清掉。
2. 检查 [workspace.blood](../../native/workspace.blood) 和 [package.lock](../../native/package.lock)。当前锁定 Blood `0.0.26` 和 BloodlineUI [`a0a0a769`](https://github.com/boomytc/BloodlineUI/commit/a0a0a76957a969b543a4b62d9f5e464d1e0404cd)。
3. 现成产物在 `native/build/`，本地应用为 `AmazMe.app`（`YY.MMDD.R` 北京时间版本号），ZIP 为 `AmazMe-macOS-arm64.zip`，另有 `.sha256`。在干净检出中先运行 `./start.sh build`。
4. 开发和验收使用临时实例。已有用户实例可能有排队任务和待确认写入，不要用它做故障注入、收费试验或清理。

## 已交付里程碑（M0–M15）

| 阶段 | 已交付能力 | 核心落点 |
| --- | --- | --- |
| M0–M7 | 25 个 Blood 基础包、单写服务、双 SQLite WAL、跨页待处理聚合、按需固定会话、轻量变更通知信号、工作台导航与问答索引、目录身份与组合故障恢复 | `am*`, `journal`, `wire`, `service`, `desktop`, `maintenance` |
| M8 | 统一多模型层（OpenAI Chat/Responses+Fast / Anthropic / Gemini / DeepSeek / 兼容 / 本地 / ZDR）、多供应商钥匙串隔离、180+ 模型目录搜索/收藏/强度记忆、三口径上下文与官方只读余额监测、图片预览灯箱、自动命名与输入预测、schema v8 | `providers/`, `vault/`, `model/`, `agentdb/models.blood`, `desktop/{model_picker,context_monitor,media_preview,input_prediction}.blood`, `qa/providers_test.py` |
| M9 | 四级自治权限（`readonly` / `ask_each` / `workspace_auto` / `isolated_auto`）、子任务单调收窄、高危命令/越界/符号链接/预算/过期/撤销守卫、Goal 三档复核与实际副作用证据校验、3 次打回自动暂停、输入框上方的短选项快捷答复、独立审批表单、原生文件选择器互斥、schema v9 | `policy/`, `agent/goal.blood`, `agentdb/policy_store.blood`, `desktop/{reply_dock,file_picker}.blood`, `qa/policy_goal_test.py` |
| M10 | 零污染 Git 临时索引检查点（`refs/amazme-rewind/`）、按轮代码审查与单轮安全撤销（2 分钟预览/300 文件/外部冲突/硬链接/ACL/所有权校验）、双 Esc 回退时间线、`@会话名` 跨会话按需检索、受控临时产物安全移至废纸篓校验、schema v10 | `agent/rewind.blood`, `command/rewind.blood`, `project/trash.blood`, `agentdb/rewind_store.blood`, `desktop/rewind_panel.blood`, `qa/rewind_test.py` |
| M11 | 受控持久后台终端运行器 `runner`（独立 PTY + 进程组、128 KiB 有界环形日志与单调游标、交互输入、就绪等待、整组回收零孤儿、PID+启动时间戳+命令指纹防误杀、物理隔离手动终端）、schema v11 | `runner/`, `agentdb/runner_store.blood`, `desktop/bg_terminal.blood`, `qa/runner_test.py` |
| M12 | 动态 Swarm（2–8 异构成员）、游标分页共享消息板（120 上限 / 20 每页）、运行时强制只读 Reviewer 自动打回返工（3 次上限自动暂停 + 下游失效传播）、2 分钟无模型巡检、多文件 Worktree 冲突检测整合与父取消级联、schema v12 | `agent/swarm.blood`, `agentcore/swarm.blood`, `agentdb/swarm_store.blood`, `desktop/swarm_panel.blood`, `qa/swarm_test.py` |
| M13 | 持久化定时/5 字段 Cron/事件调度（错过策略与防重）、无 JS 引擎有界声明式批量工具编排、Streamable HTTP/SSE MCP 解码、BloodlineUI 声明式视图、正交三轴主题工作室、扩展/MCP/技能管理、纯 Blood 中文 ITN 离线语音输入、Mac Computer Use 与浏览器守卫（600ms 焦点守卫/鼠标延迟重核/截断树拒点/禁图 OCR/一键人工接管/4 阶段中断归因）、schema v13 | `agent/{schedule,itn}.blood`, `agentcore/{scheduler,pipeline}.blood`, `mcp/stream_http.blood`, `policy/computer_use.blood`, `agentdb/m13_store.blood`, `desktop/{declarative_view,theme_studio,extension_manager,voice_input}.blood`, `qa/m13_automation_test.py` |
| M14 | 默认关闭且强制仅监听 `127.0.0.1` 的独立 Blood Web 漫游网关 `gateway`、120 秒单次配对码防重放、只读/可审批下发分级凭据、CSRF/Origin（`*.ts.net`）校验、SSE 游标补读、即时吊销、Tailscale Serve 引导与零端口停机 | `gateway/`, `desktop/gateway_panel.blood`, `qa/gateway_test.py` |
| M15 | Hardened Runtime 权限清单、北京时间 `YY.MMDD.R` 版本打包脚本（支持 `AMAZME_CODESIGN_ID` 与 `AMAZME_NOTARY_PROFILE`）、多缩放/高对比度 WCAG/VoiceOver 核验、按需视频预览、三方对标综合与安装/升级/备份/回退/卸载全生命周期验收 | `mac/{entitlements.plist,bundle.sh}`, `desktop/{a11y_scale,m15_tests}.blood`, `qa/m15_e2e_test.py` |

## 仍需在外部环境补验的真实边界

1. **收费真实模型复验**：需在获得当次费用授权后，于隔离样例项目上复跑官方 `deepseek-flash`（以及已配置的其他真实厂商密钥）端到端调用。
2. **Apple Developer ID 正式签名与公证**：本机打包默认使用 ad-hoc 签名；正式对外分发前需在配置了 `AMAZME_CODESIGN_ID` 与 `AMAZME_NOTARY_PROFILE` 的签名环境中执行 `./start.sh build` 并验证 Gatekeeper / `spctl`。
3. **全新物理 Mac 实机验收与真机移动浏览器漫游**：当前 `bundle_test.py` 与 `m15_e2e_test.py` 在同机隔离临时目录运行，尚未在全新 Apple Silicon Mac 实机及真实手机 Tailscale Serve 链路上做人工实操验收。

## 复验顺序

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
