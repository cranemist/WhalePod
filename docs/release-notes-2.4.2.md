# WhalePod 2.4.2 / 鲸舱 2.4.2

更新更稳：自动选最快源、失败/取消自动回退、更新页可以取消。A sturdier update path.

## 中文

**自动选源**
- 更新前同时探测 npm 官方源和国内镜像的 TCP 延迟，优先用更快的一个；失败自动换另一个。
- 配置了 `npmRegistry` 时先按你的设置走，失败再换源。
- 更新页日志会写明“更新源”“使用 npm 源”“换一个更新源重试”。

**自动回退**
- 更新前把当前 DSH 包目录改名备份，不复制，几乎瞬间完成。
- npm 安装失败、文件不完整或被取消时，删掉半成品并换回旧版本，再启动旧版。
- 新版本装上但后端启动失败（含启动超时、找不到依赖）时，自动换回备份的旧版本，并把该版本暂时记为“跳过”，避免反复自动更新到坏版本。
- 新版本正常就绪后才删除旧版本备份。

**取消更新**
- 更新页状态行新增“取消更新”。
- 取消会结束 npm 的整棵进程树，恢复到更新前的 DSH，再启动旧版。
- 更新在后台线程里跑，取消/日志/界面不会被 npm 阻塞。

**其他**
- 2.4.1 的更新日志改进（占满页面、可选中/复制/滚动、自动跟随、错误/警告汇总）和极简安装/更新页都包含在内。
- DSH 0.3.0-rc.1 声明需要 Node 24.22.3+；Node 24.22.1 会记录 `EBADENGINE` 警告但后端仍能运行，更新日志会完整显示。

## English

**Automatic source selection**
- Before updating, WhalePod probes the TCP latency of the official npm registry and the China mirror, then uses the faster one; failures fall back to the other.
- A configured `npmRegistry` is tried first, then the fallback.
- The update log shows the chosen source, the npm registry in use, and any switch.

**Automatic rollback**
- The current DSH package directory is renamed to a backup before installing (no copy, near-instant).
- If npm fails, the new files are incomplete, or the update is cancelled, the partial install is removed and the old version is restored and restarted.
- If the new version installs but the backend fails to start (including a startup timeout or missing dependency), the backup is restored automatically and that version is temporarily skipped so it is not re-offered in a loop.
- The backup is deleted only after the new version reaches Ready.

**Cancel**
- The update page now has a “Cancel update” action.
- Cancelling terminates the whole npm process tree, restores the pre-update DSH, and restarts the old version.
- Installation runs on a background thread, so cancelling, logging and the UI stay responsive.

**Notes**
- The 2.4.1 log improvements (full-height log, select/copy/scroll, auto-follow, error/warning counts) and the minimal update/first-run pages are included.
- DSH 0.3.0-rc.1 asks for Node 24.22.3+; Node 24.22.1 logs an `EBADENGINE` warning but the backend still runs, and the update log now shows it in full.
