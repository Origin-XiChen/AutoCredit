# AGENTS.md — AutoCredit 最高优先级接管文档

> **所有 AI / 自动化代理在阅读、修改、打包、提交或发布本项目之前，必须先完整阅读本文件。**
>
> 本文件优先级高于任何临时对话、历史习惯和自动生成建议。若其他说明与本文件冲突，以本文件为准；若本文件未覆盖且存在风险，先询问用户，不要自行决定。
>
> 接管后的第一条回复必须明确声明「已阅读 AGENTS.md」，并遵守以下开工检查。

---

## 0. 开工前强制检查

1. 完整阅读本文件，尤其是「不可违反的约束」和「发布 checklist」。
2. 执行 `git status`、`git log -5 --oneline`，确认工作区是否干净、当前版本与最近提交。
3. 读取 `package.json` 的 `version`，不要凭记忆判断版本号。
4. 确认本次任务没有触碰下文任何红线；如触碰，先向用户说明并获得确认。
5. 任何无法验证的改动都必须如实说明，不得声称「已测试」或「已发布」。

---

## 1. 项目快照

| 项目 | 值 |
| --- | --- |
| 名称 | AutoCredit |
| 当前版本 | **1.4.1**（Tauri 2 正式版）；Electron 1.1.5 为上一代实现，配置与密钥双向兼容 |
| 未发布改动 | 平台开关保存确认与失败恢复、倒计时名单同步、排队任务关停检查、总览空状态 |
| 平台 | Windows 10 / 11 桌面应用 |
| 技术栈 | Tauri 2 + Rust + React 19 + TypeScript + tauri-plugin-updater；Electron 45 + electron-vite 代码保留在 `src/main` 供历史/桥接使用 |
| 仓库 | https://github.com/Origin-XiChen/AutoCredit |
| 分支 | `main`（Tauri 2 正式版）/ `tauri-migration`（迁移记录） |
| 许可证 | GPL-3.0-only |
| 安装包产物 | Tauri：`src-tauri/target/release/bundle/nsis/AutoCredit_<version>_x64-setup.exe` + `.sig`；Electron 历史产物：`release/AutoCredit-<version>-Setup.exe`、`.blockmap`、`latest.yml` |
| 最后更新 | 2026-12-21 |

产品定位：每天在 **Trae CN、Qoder、Qoder CN、WorkBuddy、MiniMax Code** 上自动签到并领取积分。豆包为默认隐藏的实验功能，仅在设置中开启开发者模式后可见。

本项目仅供个人使用，与上述平台及其公司无任何关联。

---

## 2. 不可违反的约束

### 2.1 产品范围

- 稳定支持：Trae CN、Qoder、Qoder CN、WorkBuddy、MiniMax Code。MiniMax Code 默认关闭，需在主开关旁「已关闭」按钮的弹窗中手动开启。
- 实验支持：豆包。**默认必须隐藏**，只有 `settings.developerMode === true` 时才显示、才允许启用。
- 关闭开发者模式时，必须自动停用豆包（`apps.doubao.enabled = false`），并禁止再次启用。
- Trae 显示名统一为 **Trae CN**；内部 id 仍为 `trae`，不要改 id。
- 不要新增未经验证的签到平台；新增实验适配器必须遵守「默认隐藏 + 开发者模式」规则。

### 2.2 签到规则

- **Trae**：只支持中国版（trae.cn）。国际版（trae.ai）没有每日签到，必须识别并提示「国际版没有每日签到，无需签到」，不得发起签到请求。
- **WorkBuddy**：只支持中国版（`*.cn` 域名）。国际版同样跳过并提示，不得发起签到请求。
- **Qoder / Qoder CN**：签到日从 **10:00** 起算，`checkinResetHour = 10`。
  - 10:00 前探测到的「已领取」属于前一天，不能记为当天已完成。
  - 10:00 前手动签到也只记前一天，不能阻止当天签到。
  - 失败重试次数按签到日结算，10:00 前失败不消耗当天次数。
  - 其他程序 `checkinResetHour = 0`（自然日）。
- 同一天同一程序只成功签到一次；失败按调度器的间隔重试。
- 签到前右下角倒计时弹窗可取消；全屏应用运行时自动跳过。该规则只适用于签到倒计时，登录失效 / 配置缺失等需要手动处理的提醒不受影响。

### 2.3 界面与弹窗

- 整体风格：极简、扁平、克制；禁止玻璃拟态、渐变、重阴影、花哨装饰。
- 顶部栏与侧边栏使用卡片底色与细分隔线，内容区是平面面板，不要给内容区再加卡片外框。
- 窗口的最小化、最大化、还原、拖动、缩放动画必须平滑。
- 右下角签到倒计时弹窗：
  - 必须是纯圆角矩形，无图标、无彩色背景、无边框、无重阴影。
  - 淡入淡出动画，禁止瞬间显示/隐藏。
  - 位置：距屏幕右侧 **18px**，距任务栏 **24px**，确保四角完整可见。
  - 高度随程序数量动态变化，不得留固定空白。
  - 卡片必须使用 `box-sizing: border-box`，防止 padding 导致底部圆角被裁切。
  - 倒计时结束后弹窗不关闭：右侧圆环转为黄色 + 三个跳动点表示签到中；全部成功或已签到后转为绿色勾，失败转红色 ×，停留约 1.1 秒再淡出关闭。
  - 设置中的 `showCheckinPopup` 只能关闭上述签到倒计时提醒；关闭后定时签到直接静默执行，不再创建倒计时窗口。
- 右下角「需要手动处理」提醒：
  - 已启用的可见程序进入 `needs-auth` / `needs-setup` 时弹出，列出程序与原因，可直达对应程序的设置行。
  - 必须绕过 `showCheckinPopup` 与全屏静默策略；不得新增开关关闭该提醒。
  - 多个程序同时需要处理时合并到同一个窗口；同一状态恢复前不重复弹，状态恢复后自动关闭。
  - 已关闭的程序不弹该提醒，其状态仍通过总览的「已关闭」按钮与跑马灯展示。
- 豆包静默签到（`settings.doubaoSilent`）：
  - 默认关闭；开启前必须弹窗说明会读取本机登录 Cookie、使用非公开接口、官方风控（710010702）与仅个人账号支持等风险。
  - 静默模式读取豆包 Chromium `Cookies`（运行中通过 DuplicateHandle 热提取）并用 DPAPI + AES-GCM 解密，Cookie 只在内存中使用，不落盘、不写日志。
  - 710010702 必须映射为 `unavailable` 且当天不再重试；`needs-auth` 才提示重新登录；Cookie 读取失败映射 `needs-setup`。
  - 关闭静默开关时继续使用原有 CDP 客户端模拟点击；静默模式不得触发客户端重启。
- 更新反馈必须使用应用内状态条/弹窗，不要再用系统 `dialog.showMessageBox`。

### 2.4 启动、托盘与卸载

- 双击启动必须显示主界面；只有开启「开机自启动时最小化到托盘」时才隐藏到托盘。
- 关闭窗口默认最小化到托盘，签到计划继续运行。
- 托盘常驻；右键菜单包含显示、立即签到、主开关、设置、检查更新、退出。
- 托盘「检查更新」必须打开主窗口并跳到「设置 → 关于」，使用应用内结果条反馈。
- 安装包必须包含注册到 Windows「设置 → 应用」的卸载程序。
- 卸载默认保留本机配置与加密令牌，重新安装后可继续使用。

### 2.5 更新

- 必须保留 GitHub Releases 自动更新（tauri-plugin-updater）。
- 设置 → 关于提供「检查更新」按钮；结果显示在应用内状态条。
- 设置 → 关于提供「接收 dev 版本」开关；开启后 `allowPrerelease = true`。
- 发现新版本后打开应用内更新窗口：渲染完整公告，并行测速全部镜像；用户选择镜像后下载全量安装包，签名校验通过后提示重启安装。
- 后台自动检查失败不得打断用户；只有手动检查才显示失败信息。
- 发布构建完成后默认**不覆盖安装本机**；保留用户当前版本用于实际更新流程测试，只有用户明确要求时才安装/覆盖。
- 发布必须是正式版（`isPrerelease = false`），并设为 Latest。

### 2.6 安全与隐私

- Qoder / Qoder CN 的 PAT 必须使用 Windows DPAPI 加密保存在本机，并兼容 Electron `safeStorage` 的 Chromium `v10`（AES-256-GCM）格式。
- MiniMax Code 的独立授权令牌（access / refresh）必须使用 DPAPI 加密保存在本机数据目录，日志中不得出现令牌内容。
- 日志与配置只保存在本机用户数据目录；**任何日志都不得包含令牌、Cookie 或完整登录态**。
- 不引入遥测、埋点、远程上报；更新检查只访问本项目 GitHub Release。
- 不要把用户本机的登录态、令牌、路径写入仓库或提交历史。
- 安全说明与漏洞报告方式见 `SECURITY.md`。

### 2.7 Git 与发布

- 只允许 **XiChen** 和 **DeepSeek** 作为提交作者；不得出现其他 AI 标识或工具署名。
- 不要改写历史、不要 force push `main`。
- 每次发布使用独立、聚焦的提交；不要混入无关格式化或调试代码。
- 不要在用户未明确要求时提交、推送或发布。
- 发布前必须清理临时脚本、测试 profile、截图等中间产物。

---

## 3. 架构地图

```
src/
  main/                     Electron 主进程
    index.ts                组合根：窗口、IPC、调度器、适配器、托盘、更新初始化
    scheduler.ts            定时/补签/重试/探测，签到日边界在此应用
    date.ts                 localDateKey、checkinDateKey(resetHour)
    store.ts                配置、登录态、日志、安全存储
    windows.ts              主窗口、弹窗窗口、显示/隐藏
    tray.ts                 托盘菜单
    updater.ts              electron-updater + update:status 事件
    logger.ts               本地日志
    http.ts                 请求封装
    fullscreen.ts           全屏检测
    checkin/
      types.ts              Adapter / Readiness / ProbeResult / Outcome / locate
      paths.ts              路径展开（%VAR%、~）、目录扫描等定位辅助
      trae.ts               Trae CN 签到（含国际版识别）
      qoder.ts              Qoder / Qoder CN（PAT）
      workbuddy.ts          WorkBuddy（含国际版识别）
      minimax.ts            MiniMax Code 占位适配器（真实签到仅在 Tauri 后端）
      doubao.ts             豆包实验签到（CDP 调试端口）
  preload/index.ts         contextBridge 暴露 AutoCreditApi
  shared/
    constants.ts            APP_META、APP_ORDER、visibleAppIds、默认配置
    types.ts                共享类型（AppId、BootstrapState、UpdateStatus 等）
  renderer/
    src/App.tsx             页面框架、更新就绪弹窗、通知、导航
    src/Overview.tsx        总览
    src/Settings.tsx        设置（启动与时间 / 程序与账号 / 通用 / 关于）
    src/Logs.tsx            日志
    src/ui.tsx              通用组件（AppGlyph、Switch、StatusPill 等）
    src/popup.tsx / .css    右下角签到倒计时弹窗
    src/attention.tsx / .css 右下角「需要手动处理」提醒窗口
    src/styles.css          全局样式
```

src-tauri/                  Tauri 2 主程序后端
  src/main.rs               Windows 入口（release 隐藏控制台）
  src/lib.rs                插件、setup、托盘、调度启动、主窗口关闭行为
  src/commands.rs           全部 IPC 命令（与 window.autoCredit 对应）
  src/models.rs             共享类型、签到日、App 元数据
  src/store.rs              配置/日志目录、DPAPI + Electron v10 安全存储兼容
  src/logger.rs             内存 + 每日 JSONL 日志、脱敏
  src/scheduler.rs          定时/补签/重试/探测、全屏抑制、弹窗触发
  src/popup.rs              右下角签到弹窗窗口与 10 秒倒计时
  src/attention.rs          右下角「需要手动处理」提醒窗口与去重
  src/tray.rs               托盘菜单与 tooltip（dev 显示 AutoCredit-dev）
  src/fullscreen.rs         SHQueryUserNotificationState 封装
  src/checkin/              Rust 适配器（trae / qoder / workbuddy / minimax / doubao）
  src/checkin/minimax_auth.rs  MiniMax Code 独立 OAuth 设备码授权、DPAPI 存储与自动续期
  src/checkin/doubao_silent.rs 豆包 Cookie 热提取、解密与 HTTP 静默签到
  tauri.conf.json           窗口、更新器、NSIS 品牌素材
  capabilities/default.json 主窗口与弹窗权限
  updater.key(.pub)         更新签名密钥（私钥已被 .gitignore 忽略）

src/renderer/src/tauri-api.ts   Tauri 环境下注入 window.autoCredit（invoke/listen）
vite.tauri.config.ts            主界面与 popup / prompt / attention 多入口构建

installer/                      自绘安装引导器（Tauri）
  index.html / src/             安装窗口 UI（标题栏、立即安装、路径、更多设置）
  src-tauri/src/lib.rs          嵌入 NSIS、静默安装、桌面快捷方式、窗口控制
  src-tauri/resources/          setup-embedded.exe（构建时复制，已忽略）
scripts/installer.mjs           引导器 prepare / dev / build 编排
```

关键机制：

- `visibleAppIds(settings)` 是豆包可见性的唯一入口；总览、设置、日志、调度器都必须使用它。
- 适配器统一实现 `readiness / detect / probe / checkIn`；`Readiness.status` 可覆盖默认状态（国际版用 `unavailable`）。
- 签到日由 `checkinDateKey(APP_META[id].checkinResetHour ?? 0)` 计算，所有「是否已完成 / 探测日 / 尝试次数」都必须使用它，不要直接用自然日。
- 主进程通过 `update:status` 推送更新状态；`ui:settings-about` 用于托盘跳转关于页。
- 渲染层只能通过 `window.autoCredit` 调用主进程能力，不要直接使用 Node API。
- 程序定位统一走适配器的 `locate()`（设置页「自动搜索」）：`customPath` 表示登录态 / 数据路径，`customExePath` 表示客户端路径；两者留空时自动检测，填写了但不存在时也必须回退到自动检测，不能因路径失效导致签到整体失败。
- **渲染层桥接**：`installTauriApi()` 在检测到 `__TAURI_INTERNALS__` 时注入同签名的 `window.autoCredit`；Electron preload 保留用于历史兼容。
- Tauri 数据目录默认仍为 `%APPDATA%\AutoCredit`；设置 `AUTOCREDIT_DATA_DIR` 可指向隔离目录用于测试，避免影响正式配置。
- Tauri 安全存储必须兼容 Electron `safeStorage` 的 Chromium `v10`（AES-256-GCM）格式，密钥来自 `Local State` 的 `os_crypt.encrypted_key`（DPAPI 保护）。
- Tauri 构建命令：前端 `npm run build:tauri`，开发 `npm run tauri:dev`，安装包 `npm run tauri:build`；签名需设置 `TAURI_SIGNING_PRIVATE_KEY`（`src-tauri/updater.key` 的内容）与空密码。
- 新旧版本迁移：`src-tauri/installer-hooks.nsh` 在 NSIS `PREINSTALL` 阶段结束旧进程、清理 Electron 自启项并静默调用旧版卸载器，保留 `%APPDATA%\AutoCredit`。Electron 自动更新无法跨到 Tauri，1.1.5 用户需手动运行 1.2.0 安装包，配置与 PAT 会自动沿用；后续升级由 Tauri 更新器接管。
- 安装引导器：`npm run installer:build` 会先复制当前版本的 NSIS 安装包到 `installer/src-tauri/resources/setup-embedded.exe`，再构建自绘安装窗口；安装时以 `/S /D=<路径>` 静默调用内置 NSIS。`npm run installer:dev` 用于界面调试；`AUTOCREDIT_INSTALLER_DRY_RUN=1` 可跳过真实安装、只验证状态流转。引导器输出为 `installer/release/AutoCredit-Setup-<version>.exe`。

---

## 4. 修改流程

1. 阅读相关源码，不要凭记忆修改。
2. 只做任务要求的最小改动；不要顺手重构、加无关抽象或改文案风格。
3. 涉及签到逻辑时，先确认签到日边界、国际版判断和开发者模式没有被破坏。
4. 完成前必须运行：
   ```bash
   npm run typecheck
   npm run build:tauri
   cargo check --manifest-path src-tauri/Cargo.toml
   ```
   涉及 Electron 历史实现时，再运行 `npm run build`。
   涉及安装包或发布时，再运行 `npm run tauri:build`（需设置签名环境变量）。
5. 尽量实际启动应用验证 UI；Tauri 测试用 `AUTOCREDIT_DATA_DIR` 指向隔离目录，避免影响正式配置与托盘实例。
6. 如改动影响行为或版本，更新本文件的「项目快照」和「版本进度」。
7. 向用户汇报：改了什么、验证了什么、未验证什么、是否已提交/发布。

---

## 5. 发布 checklist（必须逐项完成）

- [ ] 用户明确要求发布。
- [ ] `package.json`、`package-lock.json`、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.toml` 版本一致，`Cargo.lock` 随构建更新。
- [ ] `npm run typecheck`、`npm run build:tauri`、`cargo check --manifest-path src-tauri/Cargo.toml` 通过。
- [ ] 设置 `TAURI_SIGNING_PRIVATE_KEY`（`src-tauri/updater.key` 内容）与空密码，`npm run tauri:build` 成功，生成 `AutoCredit_<version>_x64-setup.exe` 与 `.sig`。
- [ ] 已实际验证关键界面或签到流程；无法验证的部分已如实说明。
- [ ] 默认不覆盖安装本机，保留用户当前版本用于测试更新；仅在用户明确要求时安装/覆盖。
- [ ] 已更新本文件的「当前版本」「最后更新」「版本进度」。
- [ ] 只暂存本次相关文件，确认没有临时脚本、日志、截图、用户数据。
- [ ] 提交作者只有 XiChen / DeepSeek，提交信息聚焦本次变更。
- [ ] 已推送 `main`，且没有 force push。
- [ ] 生成包含版本号、完整 Markdown notes、`pub_date`、签名与 Windows 安装包 URL 的 `latest.json`。
- [ ] GitHub Release 使用 `v<version>` 标签，正式版，设为 Latest。
- [ ] Release 附件包含安装包、`.sig`、`latest.json` 三项。
- [ ] 发布后核对 `releases/latest/download/latest.json` 的版本、签名与公告，并核对资产 SHA-256。

---

## 6. 版本进度

> 维护规则：每次发布必须在此表追加一行，并同步更新第 1 节的当前版本与最后更新时间。版本事实以 `package.json` 和 GitHub Release 为准。

| 版本 | 主要变更 |
| --- | --- |
| 1.0.0 | 初始公开版本：Trae CN、Qoder、Qoder CN、WorkBuddy 每日签到；托盘常驻；NSIS 安装/卸载；GitHub 自动更新 |
| 1.0.1 | 双击启动打开主界面；新增开机自启动最小化选项；完善自动更新与卸载注册 |
| 1.1.0 | 新增豆包实验签到（默认隐藏，开发者模式启用）；新增 Trae / WorkBuddy 国际版无需签到提醒；新增「接收 dev 版本」开关 |
| 1.1.1 | 设置 → 关于新增「检查更新」入口与版本提示；Trae 显示名统一为 Trae CN |
| 1.1.2 | Qoder / Qoder CN 签到日改为 10:00 起算，修复前一日状态被误判为当天已完成导致的漏签 |
| 1.1.3 | 更新结果改为应用内状态条与自绘弹窗，移除系统对话框；NSIS 安装向导加入品牌图标、横幅与侧栏 |
| 1.1.4 | 设置页支持为 Trae CN、WorkBuddy、豆包手动填写/浏览/自动搜索路径；自动搜索兼容非默认安装目录，自定义路径无效时自动回退 |
| 1.1.5 | 设置新增「签到提醒窗口」开关（`showCheckinPopup`），关闭后静默签到；精简 Electron 语言包与冗余运行时依赖，减小安装体积 |
| 1.2.0 | 迁移至 Tauri 2：Rust 后端、同一 React 渲染层、托盘/单实例/自启/弹窗、DPAPI + Electron v10 密钥兼容、内置更新器；安装器自动静默卸载 Electron 旧版并保留 `%APPDATA%\AutoCredit` 数据；签到提醒新增倒计时 → 黄色三点签到中 → 绿色勾/红色 × 状态流转；新增自绘安装引导器（名称、立即安装、路径、更多设置） |
| 1.2.11 | 更新窗口展示全部镜像测速结果并支持点击任一镜像下载；公告改为拉取 GitHub Release 并渲染 Markdown；镜像区改为上滑抽屉且弹窗高度固定，内容加载时不再跳变；更新检查失败时自动回退镜像获取 `latest.json` |
| 1.2.12 | 修复开机签到开关不生效：`bootCheckin` 未进入设置补丁导致前后端状态回滚；新增公共「开机联网后立即签到」，对所有已启用程序生效；每程序立即签到仅在开启独立签到时间后可用 |
| 1.2.13 | 修复 Trae CN 签到提示「当前参与用户太多」：改用 `aha/TinyStorage` 中解密出的真实设备号，并让签到请求携带 `req_source` 与客户端一致 |
| 1.2.14 | 镜像测速改为与真实下载一致的普通 GET，放宽测速与下载超时，新增 gh-proxy.org 并并行检查镜像；测速未通过的镜像仍可手动尝试 |
| 1.3.0 | 新增 MiniMax Code 每日签到（读取 `~/.minimax/auth` OAuth 登录态）；仪表盘重做：启用的程序显示卡片，已关闭的程序收进底部折叠区，支持展开后直接启用 |
| 1.3.1 | 更新窗口镜像抽屉改为浮层：绝对定位上滑、顶部圆角与阴影、公告区不再被挤压；抽屉打开时保留公告底部滚动空间 |
| 1.3.2 | 已关闭签到改为英雄区按钮 + 管理弹窗；关闭状态每 15 分钟探测并在主开关区提示变化；主界面增加状态跑马灯；更新镜像抽屉一次展开全部源 |
| 1.3.3 | 更新镜像抽屉改为直接覆盖内容的纸片样式，移除遮罩与阴影；支持收起为底部标题条并随时展开 |
| 1.3.4 | 参考 Novelist 1.7.16：镜像选择改为贴着选择行上沿向上抽出的纸片（clip-path 揭示 + 轻微上移），选中后自动收起并在行内显示镜像与速度；点外部或再点选择行收起 |
| 1.3.5 | 新增「需要手动处理」提醒窗口：已启用程序进入 NeedsAuth/NeedsSetup 时右下角弹出，列出程序与原因，可直达设置；不受签到提醒开关与全屏静默影响，状态恢复前不重复弹 |
| 1.3.6 | 仓库与界面文案维护：README / SECURITY / AGENTS 同步 MiniMax Code、Tauri 更新流程与特殊提醒策略；修正关于页更新说明与工作方式描述；安装器不再显示会误导的自身版本号 |
| 1.3.7 | 豆包实验性静默签到：可选读取本机登录 Cookie 直接调用接口（默认关闭，开启前警告）；运行中通过 DuplicateHandle 热提取 Cookie，DPAPI + AES-GCM 解密；710010702 风控映射为不可用且当天不重试，失败可回退原有 CDP 模式 |
| 1.3.8 | 修复开机立即签到跨签到日的问题：立即签到改为一次性触发，Qoder / Qoder CN 在 10:00 切换签到日后不再忽略设定时间提前签到 |
| 1.3.9 | 主界面下次签到时间感知开机立即签到：`runtime.bootPending` 为真时显示“开机联网后”，触发后恢复按设定时间显示 |
| 1.4.0 | MiniMax Code 独立授权：设置页通过 OAuth 设备码授权一次，AutoCredit 用 DPAPI 保存自己的 access / refresh token 并在过期前自动续期，不再需要每天打开客户端；没有独立授权时仍回退本机客户端登录态 |
| 1.4.1 | 修复一批稳定性与隐私问题：豆包静默 Cookie 改为内存解析不落盘，claim 需明确成功确认并支持多 profile 与新版加密判定；提醒窗口补齐权限与状态联动；修复路径解析 panic、WorkBuddy 断网误报、MiniMax 设备码轮询竞态/地区推断/续期回退、Trae 检测误报、豆包 CDP 任务识别与风控映射；修正 Qoder 10:00 签到日前端显示；修复设置高亮/Switch 状态、更新状态持久化与手动检查重试、日志初始化竞态、探测阻塞调度、多屏弹窗定位；Tauri 端实现「接收 dev 版本」预发布检查；安装失败不再丢失安装包；关闭开发者模式禁止开启豆包静默签到 |
| 未发布 | 修复关闭平台后开关停在中间态：写入成功才确认，回执与状态广播按快照序号合并，失败或超时可重试；已关闭平台从倒计时中移除，批量与定时签到开始前复核开关，关停不等同于取消当天签到；已发出的请求保留真实结果；所有平台关闭时显示「暂无计划」；结果弹窗停留约 1.1 秒 |

---

## 7. 历史坑与既定决策

- **开关与状态同步**：仅等待 `state:update` 会在事件缺失时让开关停在等待状态。Tauri 保存命令返回与广播相同的快照，主界面按进程内 `revision` 忽略旧消息。倒计时中关闭平台只移除待执行项，不写入当天 `cancelled`；已开始的任务完成后再建立关闭状态基线。
- **弹窗被任务栏裁切**：使用全屏坐标定位底部会裁切圆角；最终位置是右侧 18px、任务栏上方 24px。
- **弹窗底部尖角**：`.popup-card` 未设置 `box-sizing: border-box` 时，padding 会撑出窗口边界。
- **开发版 Electron 启动即退出**：与已安装正式版的单实例锁冲突；测试必须使用独立 `--user-data-dir`。
- **豆包静默签到可行，但受风控与凭据读取限制**：`detail/checkin` 接口只认 `doubao.com` 登录 Cookie，实测无需 `a_bogus` / `msToken`，`device_id` 为空也可；本机 detail 接口返回 `code=0` 且含 `daily_signin`。Cookie 存在客户端 Chromium `Cookies` SQLite 中，客户端运行时被独占锁定，需要用 DuplicateHandle 热提取或先完全退出客户端；解密依赖 DPAPI + AES-GCM，新版 v20 app-bound 加密可能读不了。`710010702` 是官方账号级临时风控（不是签名错误），HTTP / CDP / 手动点击都可能被拦，反复重试会加重；`710012001` 才是会话失效。仅个人账号有 `daily_signin`，企业 / 飞书工作账号没有该任务。接口参数与活动规则可能随客户端更新变化。
- **豆包单实例限制**：若豆包已普通运行且未开调试端口，当前 CDP 实现需要先完全退出再签到；静默 Cookie 方案（1.3.7 起，默认关闭）可避免重启。
- **开机立即签到只触发一次**：程序一旦进入调度就从 `boot_immediate` 移除，不能把它当成整天的“忽略设定时间”开关；否则 Qoder 在 10:00 切换签到日后会提前签到。
- **Qoder 10:00 刷新**：10:00 前的签到属于前一天，所有完成状态与重试计数必须按签到日计算。
- **国际版无签到**：Trae 国际版（trae.ai）与 WorkBuddy 国际版都不应调用签到接口，只提示并标记不可用。
- **更新弹窗风格**：用户明确要求应用内自绘弹窗，不要再恢复系统原生对话框。
- **需要手动处理的提醒不可关闭**：登录态失效 / 配置缺失提醒必须绕过 `showCheckinPopup` 与全屏静默，且只针对已启用程序；不要把该提醒并入签到倒计时开关。
- **本机更新测试优先**：发布后默认不要覆盖安装本机，保留用户当前版本用于验证更新检查、更新窗口和镜像下载流程；只有用户明确要求时才安装新版本。
- **提交署名**：历史要求提交中只出现 XiChen 和 DeepSeek，不要添加其他 AI 工具标识。
- **跨电脑路径差异**：Trae / WorkBuddy / 豆包可能安装在非默认目录，登录态目录也可能被改名或重定向；自动搜索必须覆盖常见目录并允许用户在设置中手动填写 `customPath` / `customExePath`，且无效自定义路径要自动回退。
- **Tauri 密钥兼容**：Electron `safeStorage` 在 Windows 上是 Chromium `v10`（AES-256-GCM），不是裸 DPAPI；Rust 端必须读取 `Local State` 的 `os_crypt.encrypted_key` 解密，保存时也写回 `v10` 以保持两版互通。
- **Trae 过期时间字段**：`expiredAt` / `refreshExpiredAt` 实际可能是 ISO 字符串而非毫秒数；Rust 反序列化需同时兼容数字与字符串，否则整个登录态会被判为不存在。
- **Tauri 窗口尺寸**：主窗口内容区仍是 1120×760；无边框可缩放窗口会多出约 8px 透明拖拽边框，加上界面本身 10px 透明留白，属于预期表现。
- **MiniMax Code 登录态**：账号 API 读取 `~/.minimax/auth/prod/<cn|io>/mcode-public/auth.json` 中的 OAuth `accessToken`（`mmoat_` 前缀），签到接口为 `/minimax-cloud/api/v1/signin/status` 与 `/claim`，必须携带 IANA `timezone_id`；客户端令牌约 1 小时有效，关闭客户端后不会自行续期。因此新增 MiniMax 独立授权：设置页通过 OAuth 设备码（`account.minimax.cn` / `account.minimax.io`，`client_id=mcode-public`，PKCE S256，scope `agent.default`，audience `agent-backend`）让用户确认一次，AutoCredit 保存并自动刷新自己的 access / refresh token，不读取也不写回客户端 `auth.json`；没有独立授权时仍回退客户端登录态。不要复用客户端的 refresh token 写回，客户端有 `generation` / `loginEpoch` 校验，会让客户端掉登录。
- **Tauri 更新发布**：GitHub Release 需额外提供 Tauri 的 `latest.json` 与 `.sig`，与 Electron 的 `latest.yml` / `.blockmap` 不能混用。

---

## 8. 文档维护

- 本文件是最高优先级接管文档，任何 AI 在改动前必须阅读并在首条回复中声明。
- 每次发布都必须更新第 1 节和第 6 节；不要把过期版本留在文档里。
- 新增或修改硬约束时，同步更新本文件对应章节，并在第 7 节补充原因。
- 如果本文件与代码实际行为不一致，先停止发布，查清事实后再更新文档或代码，不能两边长期矛盾。
