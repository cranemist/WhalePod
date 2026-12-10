# 鲸舱 WhalePod

**DeepSeek Harness 的 Windows 桌面客户端 / GUI 外壳**：浏览器式标签页、原生控制台、待批准请求、DeepSeek 余额、托盘图标、后台守护。用 Rust + Win32 + Direct2D + WebView2 写成，界面有简体中文、English、日本語、한국어四种语言。

关键词：DeepSeek、DeepSeek Harness、DSH、Windows 桌面客户端、桌面外壳、GUI、AI 编程助手、coding agent、AI agent、WebView2、Rust、Win32、Direct2D、DeepSeek 余额、多标签页、托盘、后台守护、开源。日本語：DeepSeek デスクトップクライアント、コーディング AI。한국어: DeepSeek 데스크톱 클라이언트, 코딩 AI.

![鲸舱控制台](docs/screenshot-zh.png)

## 这是什么

[DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness)（简称 DSH）是 DeepSeek 的编程 AI，用 npm 包 `@deepseek-ai/dsh` 安装，后端命令是 `dsh --profile web`，平时在浏览器里用。

鲸舱是它的 Windows 桌面外壳：

- 不用一直开着浏览器标签页，壳里就能开多个 DSH 页面。
- 关掉窗口、关掉标签页、误杀窗口，正在干活的 AI 都不受影响。
- 后端崩溃或端口被占时，守护进程会自动恢复或换端口。
- 不打开网页时，网页组件完全释放，内存压到最低。

壳不修改 DSH，也不给它额外权限。AI 仍然跑在原来的 DSH 后端里，沙箱和批准规则和浏览器里用 DSH 完全一样。

## 功能

- **浏览器式标签页**：控制台标签固定；DSH 页面、DeepSeek 对话、开放平台、API 文档都可以开在标签里；标签可以休眠、重新加载、用系统浏览器打开、复制链接。
- **原生控制台**：后端状态、PID、端口、运行时长、正在运行的任务、待批准请求、DSH 版本、Node 版本、内存占用、日志；启动中、更新中、出错时各有对应的页面。
- **批准和提问**：AI 要执行命令、改文件、访问网络时会请求批准。APP 里开着页面时在页面里批准；没有页面时由控制台弹询问框或右下角提醒，不抢焦点。
- **托盘和后台守护**：窗口收到托盘后后端继续跑；窗口被关掉或误杀时守护会自动把窗口恢复；后端崩溃会自动重启。
- **DeepSeek 余额**：控制台显示 API 余额、今天和本月的消耗（按余额变化估算），可以打开开放平台看用量详情。
- **工作区和安全**：AI 默认在 `%USERPROFILE%\WhalePod-workspace` 里干活，和程序文件分开，改不到壳自己。
- **四种语言**：简体中文、English、日本語、한국어，随时在菜单里切换。
- **任意路径**：程序放在任何目录都能用，包括带空格、带中文的路径。

## 系统要求

- Windows 10 或 Windows 11，64 位（x64）。
- Microsoft Edge WebView2 运行时（Windows 11 自带；Windows 10 一般也已随 Edge 安装）。
- Node.js **24.9 或更高版本**和 DSH：第一次启动会自动检测；缺了会显示“安装运行环境”页，点“自动安装”就会下载 Node.js、从 npm 安装 DSH，装在数据目录里，不需要管理员权限。也可以按老办法手动装：

  ```powershell
  npm install -g @deepseek-ai/dsh
  ```

## 安装

### 安装程序（推荐）

1. 从 [Releases](https://github.com/cranemist/WhalePod/releases) 下载 `WhalePod-<版本>-setup.exe`。
2. 运行。默认装到 `%LOCALAPPDATA%\Programs\WhalePod`，可以改目录；可以选建桌面快捷方式、加到开始菜单、装完启动。
3. 按用户安装，不需要管理员权限。装完会在“设置 → 应用”里出现卸载项。

### 免安装 zip

下载 `WhalePod-<版本>-win-x64.zip`，解压后运行里面的 `WhalePod\WhalePod.exe`。`core\dsh-guard.exe` 要和主程序放在一起，不能只拷主程序。

### 装好之后

第一次启动时，壳会自动找 Node.js 和 DSH；如果缺，会先显示安装页，点“自动安装”即可（有进度、可重试、断点续传），装完自动启动后端。看到“运行中”就可以用了。数据、日志和网页缓存放在 `%LOCALAPPDATA%\WhalePod`。

## 使用

### 标签页

- 左上角的 **+** 新建 DSH 页面标签；`Ctrl+T` 也可以。
- `Ctrl+W` 关标签，任务在后台继续；`Ctrl+Tab` 切换标签；`Ctrl+Shift+T` 重新打开刚关掉的标签。
- 控制台右上角的 **在 APP 内打开** 打开 DSH 页面；右边的小箭头可以选择打开 DeepSeek 对话、开放平台、API 文档。
- 右键点标签有“用浏览器打开”“复制链接”“重新加载”“关闭”。

### 控制台

控制台一直存在，关不掉。这里能看到：

- 后端是否运行、PID、端口、运行了多久；
- AI 正在跑几个任务；
- 有多少待批准的请求；
- DSH 和 Node 的版本；
- 后端、页面、窗口各占多少内存；
- 后端日志（出错、提醒、普通信息用不同颜色）；
- DeepSeek 账户余额和消耗。

### 批准和提问

AI 需要越出沙箱执行命令、改文件或访问网络时，DSH 会发出批准请求：

- APP 里开着页面（或浏览器里开着 DSH 页面）时，请求交给页面处理，壳不弹窗。
- 没有页面时，窗口在前台就弹询问框；窗口在后台或收到托盘就弹右下角提醒。
- 回答只有“允许一次”和“拒绝”，和 DSH 原版一致。

AI 有问题要问你时也一样：有页面就在页面里回答，没有页面就在控制台弹出来。

### 托盘和后台守护

- 点窗口右上角的 ×，可以选退出、收到托盘或取消。
- 收到托盘后窗口隐藏，后端和任务照常运行，单击托盘图标回来。
- 守护进程看管后端；后端崩溃会自动重启，窗口被误杀会自动恢复。
- 退出程序时，后端一起停止；正在运行的任务会被中断，对话记录保留。

### 工作区

工作区是 AI 执行命令、读写文件时默认所在的目录。

- 默认是 `%USERPROFILE%\WhalePod-workspace`，不存在会自动创建。
- 在 **⋯ → 更改工作区…** 里换。换完要重启后端才生效；有任务在跑时会先提醒。
- 控制台上一直显示当前工作区。

这个默认值是有意为之：旧版把程序所在文件夹当工作区，AI 可以改壳自己的 exe、配置和源码。现在工作区和程序目录分开了。

### 界面语言

控制台右下角的地球按钮点开是语言列表：**跟随系统**、简体中文、English、日本語、한국어。

- 默认跟随系统：系统界面语言是简体中文、日本語、한국어时用对应语言；其他语言（法语、俄语等）一律用 English。
- 某条译文缺失时逐条退回 English，不会显示空白。
- 也可以固定一种语言；固定后存进配置，下次启动继续用。选“跟随系统”会清除保存的语言。
- 切语言会重建界面字体，控制台、菜单、托盘提示和守护日志都跟着换。

### DeepSeek 余额

控制台的“DeepSeek 账户”卡片显示 API 余额、今天和本月的消耗。余额来自 DSH 自带的账号插件，壳不直接接触 DeepSeek 令牌。

- 要用创建 API key 的那个账号在 DSH 里登录，余额才对得上。
- DeepSeek 没有给 DSH 查用量的接口，“今天/本月消耗”是按余额减少估算的：充值不算消耗；两次查询之间减少的钱记在上一次查询那天。
- 没登录、版本不支持账号功能、查询失败时，卡片会说明原因，并保留上一次的数字。

## 配置文件

设置文件在 `%LOCALAPPDATA%\WhalePod\config.json`。旧版放在程序旁边的 `DeepSeekHarness.launcher.json` 仍然会读，但新的设置会写到数据目录。

| 字段 | 说明 | 默认 |
|---|---|---|
| `port` | 后端端口。`0` 表示自动选择 | `3080` |
| `nodePath` | 指定 `node.exe`。不填就自动找 | 空 |
| `dshInstallDir` | 指定 DSH 安装目录。不填就自动找 | 空 |
| `nodeMirror` | Node.js 下载地址前缀。空 = 官方 nodejs.org；中文系统会优先国内 CDN，失败自动换源 | 空 |
| `npmRegistry` | npm 源。空 = 官方 npmjs；中文系统会优先 npmmirror，失败自动换源 | 空 |
| `workspace` | AI 的工作区 | `%USERPROFILE%\WhalePod-workspace` |
| `startupTimeoutSeconds` | 等后端就绪的秒数，限制在 30–900 | `180` |
| `checkUpdates` | 定时检查 DSH 新版本 | `true` |
| `language` | `zh`、`en`、`ja`、`ko`。不填跟随系统 | 空 |

示例：

```json
{
  "port": 3080,
  "workspace": "C:\\Users\\Public\\WhalePod",
  "checkUpdates": true,
  "language": "zh"
}
```

修改后重启程序生效。端口被占用时，守护会自动换一个可用端口并记在日志里；如果是另一个 DSH 占着默认端口，会提示先关掉它，因为登录令牌只有它自己知道。

## 数据放在哪里

默认在 `%LOCALAPPDATA%\WhalePod`：

- `config.json`：设置
- `logs\`：每天一个日志文件
- `webview\`：网页数据、登录状态、布局和缩放
- `window.json`：窗口位置和大小
- `startup.json`、`update.json`、`balance.json`：启动时间、更新记录、余额账本

从旧版升级时，如果新的 `WhalePod` 目录还不存在、旧的 `DeepSeekHarness` 目录存在，会自动改名迁移；改名失败就继续用旧目录。测试或想隔离数据时，可以用环境变量 `DSH_HARNESS_DATA` 指定另一个目录。

## 卸载

- 设置 → 应用 → 鲸舱 WhalePod → 卸载；或者运行安装目录里的 `uninstall.exe`。
- 可以勾选“同时删除用户数据”，默认保留对话记录、设置和日志。
- 卸载会删除程序文件、快捷方式和注册表卸载项，并删掉 `uninstall.exe` 自己。

## 从源码编译

需要：

- Rust（MSVC 工具链，1.82 以上）
- Visual Studio 生成工具（提供 `rc.exe` 和链接器）
- Windows SDK

```powershell
$env:CARGO_NET_OFFLINE='true'   # 依赖已在本地缓存时用；第一次编译可以去掉
cargo build --release
cargo test --release --lib
```

编译产物：

- `target\release\harness-window.exe`：主程序
- `target\release\dsh-guard.exe`：守护
- `target\release\whalepod-setup.exe`：安装程序（平时编译不含安装内容，见下）

装到指定目录：

```powershell
.\build.ps1 -Install "D:\Programs\WhalePod"
```

打发布包（安装程序 + 免安装 zip，输出到 `dist\`）：

```powershell
.\release.ps1
```

`release.ps1` 会用 `--remap-path-prefix` 去掉程序里的本机路径，然后把主程序和守护嵌进安装程序。发布前可以检查 `dist\` 里的文件里不含本机用户名和目录。

## 项目结构

```
src/
  lib.rs             共用库 harness：配置、路径、i18n、API、IPC、进程、WebSocket
  window/            窗口程序 harness-window（安装后叫 WhalePod.exe）
    app.rs           主窗口、标签栏、菜单
    app/             批准请求、余额卡片、标签页、托盘
    console.rs       控制台页面
    web.rs           WebView2 页面
    paint.rs         Direct2D/DirectWrite 绘制
  guard/             守护程序 dsh-guard
    main.rs          看管循环、启动和恢复
    backend.rs       启动 node、收集输出、优雅关闭
    server.rs        和窗口通信、采样内存
  setup/             安装程序 whalepod-setup
res/                 图标、manifest
locale/              en.json、ja.json、ko.json（键是中文原文）
testkit/             隔离测试工具（只给开发用）
tools/               提取界面文字的脚本
docs/                README 用的截图
build.rs             用 rc.exe 编资源和版本信息
build.ps1            编译并装到指定目录
release.ps1          打安装程序和 zip
```

## 安全说明

- **不给 AI 额外权限**：AI 跑在同一个 DSH 后端里（`dsh --profile web`），沙箱和批准规则和原版 DSH 一样。
- **网页和原生界面分开**：DSH 网页、DeepSeek 网站标签和原生控制台之间没有通信桥，网页和插件改不了控制台。
- **Creator 模式的插件**放在 `~/.dsh`，只影响 DSH 网页界面，不经过壳。
- **工作区隔离**：默认工作区是 `%USERPROFILE%\WhalePod-workspace`，不是程序目录，AI 改不到壳自己的 exe、配置和源码。旧版这里是程序目录，2.3.0 已修正。
- **限制（和原版 DSH 一样）**：Windows 上的沙箱不限制读取文件，也不管进程；用户批准“完全访问”后沙箱就不起作用；AI 如果结束了窗口或后端，守护会恢复窗口/重启后端，但不能阻止已经执行的命令。
- 守护进程、管道和窗口类使用了本机私有的访问控制，只有当前用户能连。

## 常见问题

**启动后一直显示“正在启动”或“后端没有运行”**

看控制台的日志和“查看启动日志”。常见原因：没装 Node.js 24.9+、没执行 `npm i -g @deepseek-ai/dsh`、Node 不在 PATH 里。可以在 `config.json` 里用 `nodePath`、`dshInstallDir` 指定。

**端口 3080 被占用**

如果占用者是命令行或旧版启动器开的 DSH，壳不会接管（登录令牌只有它知道），会提示先关掉再点重试。也可以选择“另开一个后端”，但两个后端会同时用同一份会话数据。端口被其他程序占用时，守护会自动换端口。

**DSH 有新版本，怎么更新**

控制台会提示，点更新即可。更新会重启后端，通常几分钟；对话、插件和设置保留。新版起不来时可以一键退回上一个版本。

**余额不显示**

需要在 DSH 里登录 DeepSeek 账号，而且要用创建 API key 的那个账号。旧版 DSH 没有账号功能时查不到余额，可以点“用量详情”去开放平台看。

**换电脑或重装后数据还在吗**

数据在 `%LOCALAPPDATA%\WhalePod`，卸载时默认保留；重装后会自动接着用。想彻底清空就删掉这个目录。

**为什么没有“始终允许”**

DSH 的批准回答只有 `allowed-once` 和 `rejected`，壳没有自己加规则。

## 开发

- 界面文字直接写中文原文，运行时按 `app/locale/*.json` 查译文；新增或修改原文后用 `python tools/i18n_extract.py` 更新表，`--check` 检查缺漏。
- 测试用 `cargo test --release --lib`。图标、托盘、快捷键这类会抢焦点的功能不在自动测试里。
- 隔离测试的做法见 `testkit/drive.js` 开头的注释。
- 改动请保持现有的中文注释和模块划分。

## 署名

由 **Claude** 和 **John Lewis** 共同开发。

## 非官方声明

这是一个**非官方项目**，与 DeepSeek 没有任何关系，不代表 DeepSeek 官方。DeepSeek、DeepSeek Harness 是其各自权利人的商标。程序图标是一只黑色鲸鱼，风格上可能让人联想到 DeepSeek 的标志；如果你要再分发或商用，请自行评估商标风险。

## 许可证

[MIT](LICENSE)。可以自由使用、修改、分发，保留版权和许可声明即可。
