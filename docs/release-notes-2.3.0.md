# WhalePod 2.3.0 / 鲸舱 2.3.0

第一个开源版本。First open-source release.

## 中文

**新名字**：中文“鲸舱”，英文“WhalePod”。主程序是 `WhalePod.exe`。这是一个非官方项目，和 DeepSeek 没有关系。

**四种语言**：控制台、菜单、对话框、托盘提示和守护日志支持简体中文、English、日本語、한국어。默认跟随系统，可以在 ⋯ → 语言 里随时切换，设置会保存。

**AI 工作区**：默认改成 `%USERPROFILE%\WhalePod-workspace`，和程序文件分开。旧版默认用程序所在目录，AI 能改壳自己的 exe、配置和源码；这个版本修好了。控制台显示当前工作区，⋯ → 更改工作区… 可以换，有任务在跑时会先提醒。

**数据目录**：从 `%LOCALAPPDATA%\DeepSeekHarness` 迁移到 `%LOCALAPPDATA%\WhalePod`，第一次启动自动改名。设置文件从程序旁边的 `DeepSeekHarness.launcher.json` 挪到数据目录的 `config.json`，旧位置仍然会读。

**安装程序**：四语言界面，可以选安装目录、建桌面快捷方式、加到开始菜单、装完启动；按用户安装，不需要管理员权限；写了 HKCU 卸载项；`uninstall.exe` 可以选择同时删除用户数据，并会删掉自己。另提供免安装 zip。

**其他**：安装包和程序里不含本机路径；控制台新增工作区一栏；菜单在英/日/韩文下的宽度和截断修好了。

### 安装

1. 先装 Node.js 24.9 或更高版本，再执行 `npm install -g @deepseek-ai/dsh`。
2. 下载 `WhalePod-2.3.0-setup.exe` 安装，或者解压 `WhalePod-2.3.0-win-x64.zip` 直接运行 `WhalePod\WhalePod.exe`。

### 已知限制

和原版 DSH 一样：Windows 沙箱不限制读取文件，也不管进程；批准“完全访问”后沙箱不再起作用；AI 结束窗口或后端时，守护会恢复，但不能撤销已经执行的命令。

## English

**New name**: WhalePod (鲸舱 in Chinese). The main program is `WhalePod.exe`. This is an unofficial project and is not affiliated with DeepSeek.

**Four languages**: the console, menus, dialogs, tray tooltip and guardian logs support Simplified Chinese, English, Japanese and Korean. The default follows the system; switch at any time from ⋯ → Language, and the choice is saved.

**AI workspace**: the default is now `%USERPROFILE%\WhalePod-workspace`, separate from the program files. Older versions used the program folder, which allowed the AI to modify the shell's own exe, configuration and source; this release fixes that. The console shows the current workspace, and ⋯ → Change workspace… lets you change it, warning first when tasks are running.

**Data folder**: moved from `%LOCALAPPDATA%\DeepSeekHarness` to `%LOCALAPPDATA%\WhalePod`, renamed automatically on first start. Settings moved from `DeepSeekHarness.launcher.json` next to the program to `config.json` in the data folder; the old location is still read.

**Installer**: four-language UI, choose the install folder, optional desktop shortcut, Start menu entry and launch after install; per-user, no administrator rights; writes the HKCU uninstall entry; `uninstall.exe` can optionally delete user data and deletes itself. A portable zip is also available.

**Other**: no local paths in the installer or binaries; a workspace row in the console; menu widths and truncation fixed for English, Japanese and Korean.

### Install

1. Install Node.js 24.9 or later, then run `npm install -g @deepseek-ai/dsh`.
2. Download and run `WhalePod-2.3.0-setup.exe`, or extract `WhalePod-2.3.0-win-x64.zip` and run `WhalePod\WhalePod.exe`.

### Known limitations

Same as upstream DSH: the Windows sandbox does not restrict reading files or managing processes; approving “full access” disables the sandbox; if the AI kills the window or backend, the guardian restores it but cannot undo commands that already ran.
